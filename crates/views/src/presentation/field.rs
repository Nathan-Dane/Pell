use super::{Affinity, Anchor, Direction, Rejection, Selection};
use pell_navigation::grapheme;
use std::{ops::Range, sync::Arc};

/// The field's cap also bounds the text passed to shaping and native input.
pub const MAX_BYTES: usize = 1024;

#[derive(Clone)]
pub struct Target(Arc<()>);

pub fn validate(value: &str, byte_limit: usize) -> Result<(), Rejection> {
    check_text(value, byte_limit.min(MAX_BYTES), false)
}

fn check_text(value: &str, byte_limit: usize, cell: bool) -> Result<(), Rejection> {
    if value.len() > byte_limit {
        return Err(Rejection::TooLarge);
    }
    if value.chars().any(|ch| {
        (ch.is_control() && !(cell && matches!(ch, '\r' | '\n' | '\t')))
            || matches!(ch, '\u{2028}' | '\u{2029}')
    }) {
        return Err(Rejection::RawControl);
    }
    Ok(())
}

pub struct Field {
    value: String,
    selection: Selection,
    mark: Option<Mark>,
    limit: usize,
    cell: bool,
    target: Target,
}

struct Mark {
    replacement: Range<usize>,
    text: String,
    selection: Selection,
}

pub struct Projection {
    pub text: String,
    pub selection: Selection,
    pub marked: Option<Range<usize>>,
}

pub enum Command {
    SelectAll,
    Edge(Direction, bool),
    Move(Direction, bool),
    Delete(Direction),
}

fn anchor(byte: usize) -> Anchor {
    Anchor {
        byte,
        affinity: Affinity::After,
    }
}

fn selection(start: usize, end: usize) -> Selection {
    Selection {
        anchor: anchor(start),
        head: anchor(end),
    }
}

pub fn byte_range(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    let offset = |mut units: usize| {
        for (byte, ch) in text.char_indices() {
            if units == 0 {
                return Some(byte);
            }
            units = units.checked_sub(ch.len_utf16())?;
        }
        (units == 0).then_some(text.len())
    };
    (range.start <= range.end).then_some(offset(range.start)?..offset(range.end)?)
}

impl Projection {
    pub fn selected(&self) -> Range<usize> {
        self.selection.range()
    }

    pub fn utf16_range(&self, bytes: Range<usize>) -> Option<Range<usize>> {
        let start = self.text.get(..bytes.start)?.encode_utf16().count();
        Some(start..start + self.text.get(bytes)?.encode_utf16().count())
    }
}

impl Field {
    pub fn new(value: &str, byte_limit: usize) -> Result<Self, Rejection> {
        let limit = byte_limit.min(MAX_BYTES);
        Self::create(value, limit, false)
    }

    /// Quoted table fields can contain record separators and tabs.
    pub fn cell(value: &str) -> Result<Self, Rejection> {
        Self::create(value, MAX_BYTES, true)
    }

    fn create(value: &str, limit: usize, cell: bool) -> Result<Self, Rejection> {
        check_text(value, limit, cell)?;
        Ok(Self {
            value: value.to_owned(),
            selection: selection(value.len(), value.len()),
            mark: None,
            limit,
            cell,
            target: Target(Arc::new(())),
        })
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    /// The value may be submitted only outside composition.
    pub fn submittable(&self) -> Option<&str> {
        self.mark.is_none().then_some(&self.value)
    }

    pub fn target(&self) -> Target {
        self.target.clone()
    }

    pub fn is_current(&self, target: &Target) -> bool {
        Arc::ptr_eq(&self.target.0, &target.0)
    }

    fn check(&self, target: &Target) -> Result<(), Rejection> {
        if self.is_current(target) {
            Ok(())
        } else {
            Err(Rejection::Stale)
        }
    }

    pub fn projection(&self) -> Projection {
        let mut text = self.value.clone();
        let mut selection = self.selection;
        let marked = self.mark.as_ref().map(|mark| {
            let start = mark.replacement.start;
            text.replace_range(mark.replacement.clone(), &mark.text);
            selection = mark.selection;
            selection.anchor.byte += start;
            selection.head.byte += start;
            start..start + mark.text.len()
        });
        Projection {
            text,
            selection,
            marked,
        }
    }

    pub fn cancel(&mut self) {
        self.mark = None;
        self.target = Target(Arc::new(()));
    }

    pub fn select(&mut self, target: &Target, start: usize, end: usize) -> Result<(), Rejection> {
        self.check(target)?;
        if let Some(mark) = &mut self.mark {
            let relative = |byte: usize| {
                byte.checked_sub(mark.replacement.start)
                    .filter(|&byte| mark.text.is_char_boundary(byte))
                    .ok_or(Rejection::InvalidRange)
            };
            mark.selection = selection(relative(start)?, relative(end)?);
            self.target = Target(Arc::new(()));
        } else {
            if !self.value.is_char_boundary(start) || !self.value.is_char_boundary(end) {
                return Err(Rejection::InvalidRange);
            }
            self.selection = selection(start, end);
            self.cancel();
        }
        Ok(())
    }

    pub fn paste_budget(&self) -> Option<usize> {
        self.submittable()?;
        Some(self.limit - (self.value.len() - self.selection.range().len()))
    }

    fn replacement(
        &self,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<Range<usize>, Rejection> {
        let range = match (&self.mark, range) {
            (Some(mark), range) => {
                if let Some(utf16) = range {
                    let projection = self.projection();
                    if byte_range(&projection.text, utf16) != projection.marked {
                        return Err(Rejection::InvalidRange);
                    }
                }
                mark.replacement.clone()
            }
            (None, Some(range)) => byte_range(&self.value, range).ok_or(Rejection::InvalidRange)?,
            (None, None) => self.selection.range(),
        };
        check_text(
            value,
            self.limit - (self.value.len() - range.len()),
            self.cell,
        )?;
        Ok(range)
    }

    pub fn mark(
        &mut self,
        target: &Target,
        range: Option<Range<usize>>,
        value: &str,
        selected: Option<Range<usize>>,
    ) -> Result<(), Rejection> {
        self.check(target)?;
        let replacement = self.replacement(range, value)?;
        let local = match selected {
            Some(range) => byte_range(value, range).ok_or(Rejection::InvalidRange)?,
            None => value.len()..value.len(),
        };
        if value.is_empty() {
            self.cancel();
        } else {
            self.mark = Some(Mark {
                replacement,
                text: value.to_owned(),
                selection: selection(local.start, local.end),
            });
            self.target = Target(Arc::new(()));
        }
        Ok(())
    }

    /// Replace or commit the current mark. Return whether committed text changed.
    pub fn replace(
        &mut self,
        target: &Target,
        range: Option<Range<usize>>,
        value: &str,
    ) -> Result<bool, Rejection> {
        self.check(target)?;
        let replacement = self.replacement(range, value);
        if self.mark.is_some() {
            self.cancel();
        }
        Ok(self.apply(replacement?, value))
    }

    pub fn unmark(&mut self, target: &Target) -> Result<bool, Rejection> {
        self.check(target)?;
        let Some(mark) = self.mark.take() else {
            return Ok(false);
        };
        Ok(self.apply(mark.replacement, &mark.text))
    }

    fn apply(&mut self, range: Range<usize>, text: &str) -> bool {
        let changed = self.value[range.clone()] != *text;
        let head = range.start + text.len();
        self.value.replace_range(range, text);
        self.selection = selection(head, head);
        self.cancel();
        changed
    }

    pub fn command(&mut self, target: &Target, command: Command) -> Result<bool, Rejection> {
        self.check(target)?;
        if self.mark.is_some() {
            return Ok(false);
        }
        let head = self.selection.head.byte;
        let range = self.selection.range();
        let edge = |direction| match direction {
            Direction::Previous => range.start,
            Direction::Next => range.end,
        };
        let moved = |end, extend| {
            selection(
                if extend {
                    self.selection.anchor.byte
                } else {
                    end
                },
                end,
            )
        };
        self.selection = match command {
            Command::SelectAll => selection(0, self.value.len()),
            Command::Edge(direction, extend) => moved(
                match direction {
                    Direction::Previous => 0,
                    Direction::Next => self.value.len(),
                },
                extend,
            ),
            Command::Move(direction, extend) => {
                let end = if extend || range.is_empty() {
                    self.adjacent(direction, head)?
                } else {
                    edge(direction)
                };
                moved(end, extend)
            }
            Command::Delete(direction) => {
                let range = self.deletion(range, direction)?;
                return Ok(self.apply(range, ""));
            }
        };
        self.cancel();
        Ok(false)
    }

    // Use Source's grapheme rules with a temporary snapshot of the bounded
    // value. Field edits do not accumulate document history.
    fn adjacent(&self, direction: Direction, head: usize) -> Result<usize, Rejection> {
        let session = pell_actions::Session::new(self.value.clone());
        let text = session.document().content();
        match direction {
            Direction::Previous => grapheme::previous(text, head, self.limit),
            Direction::Next => grapheme::next(text, head, self.limit),
        }
        .map(|byte| byte.unwrap_or(head))
        .map_err(|_| Rejection::InvalidRange)
    }

    fn deletion(
        &self,
        mut range: Range<usize>,
        direction: Direction,
    ) -> Result<Range<usize>, Rejection> {
        let session = pell_actions::Session::new(self.value.clone());
        let text = session.document().content();
        let boundary = |byte| {
            grapheme::is_boundary(text, byte, self.limit).map_err(|_| Rejection::InvalidRange)
        };
        if range.is_empty() {
            let head = range.start;
            let inside = !boundary(head)?;
            if inside || direction == Direction::Previous {
                range.start = grapheme::previous(text, head, self.limit)
                    .map_err(|_| Rejection::InvalidRange)?
                    .unwrap_or(head);
            }
            if inside || direction == Direction::Next {
                range.end = grapheme::next(text, head, self.limit)
                    .map_err(|_| Rejection::InvalidRange)?
                    .unwrap_or(head);
            }
        } else if !boundary(range.start)? || !boundary(range.end)? {
            return Err(Rejection::InvalidRange);
        }
        Ok(range)
    }
}

#[test]
fn cell_line_breaks_do_not_change_single_line_fields() {
    let text = "a\r\nb\tc";
    assert!(Field::new(text, MAX_BYTES).is_err());
    let mut field = Field::cell(text).expect("cell");
    field
        .replace(&field.target(), None, "\n")
        .expect("line break");
    assert_eq!(field.value(), "a\r\nb\tc\n");
    assert!(field.replace(&field.target(), None, "\0").is_err());
}
