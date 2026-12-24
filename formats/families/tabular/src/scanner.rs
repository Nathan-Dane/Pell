use crate::Dialect;

pub(crate) const BOM: &[u8] = b"\xef\xbb\xbf";

pub const MAX_FIELDS: usize = 4096;
/// Yield to the caller for cancellation even inside a single field.
pub const MAX_STEP_BYTES: usize = 8 * 1024;

/// Absolute file offsets. The body is start..end and the ending is end..next.
/// An initial UTF-8 BOM precedes the first record.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record {
    pub start: u64,
    pub end: u64,
    pub next: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Limit {
    Fields { start: u64 },
    Offset { start: u64 },
}

#[must_use]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub consumed: usize,
    pub limit: Option<Limit>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    Complete,
    Unclosed { start: u64 },
    Limit(Limit),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Prefix,
    FieldStart,
    Bare,
    Quoted,
    AfterQuote,
    Malformed,
    AfterCr,
    AfterLf,
}

impl State {
    pub(crate) fn advance(self, byte: u8, dialect: Dialect) -> Self {
        let quote = Some(byte) == dialect.quote;
        match self {
            Self::Quoted if quote => Self::AfterQuote,
            Self::Quoted => Self::Quoted,
            Self::FieldStart | Self::AfterQuote if quote => Self::Quoted,
            _ if byte == b'\r' => Self::AfterCr,
            _ if byte == b'\n' => Self::AfterLf,
            _ if byte == dialect.delimiter => Self::FieldStart,
            // Text following a closing quote cannot reopen that field.
            Self::AfterQuote | Self::Malformed => Self::Malformed,
            _ => Self::Bare,
        }
    }
}

/// Incremental record boundaries only. The caller retains the original bytes.
pub struct Scanner {
    dialect: Dialect,
    start: u64,
    offset: u64,
    fields: usize,
    state: State,
    limit: Option<Limit>,
}

impl Scanner {
    /// Start at zero or resume at a known record boundary.
    pub fn new(dialect: Dialect, start: u64) -> Self {
        Self {
            dialect,
            start,
            offset: start,
            fields: 1,
            state: if start == 0 {
                State::Prefix
            } else {
                State::FieldStart
            },
            limit: None,
        }
    }

    /// Append complete records and consume up to MAX_STEP_BYTES. Check for
    /// cancellation before feeding the remainder. A limit is terminal and
    /// leaves the offending byte unconsumed.
    pub fn push(&mut self, bytes: &[u8], out: &mut Vec<Record>) -> Step {
        self.push_with(bytes, &mut |record, _| out.push(record))
    }

    /// Like [Self::push], reporting each complete record and its field count.
    /// A blank record has one empty field. Trailing empty fields count too.
    /// A record exceeding a limit is never reported, even on [Self::finish_with].
    pub fn push_with(&mut self, bytes: &[u8], out: &mut impl FnMut(Record, usize)) -> Step {
        let before = self.offset;
        if self.limit.is_none() {
            for &byte in bytes.iter().take(MAX_STEP_BYTES) {
                if let Err(limit) = self.advance(byte, out) {
                    self.limit = Some(limit);
                    break;
                }
            }
        }
        Step {
            consumed: (self.offset - before) as usize,
            limit: self.limit,
        }
    }

    fn advance(&mut self, byte: u8, out: &mut impl FnMut(Record, usize)) -> Result<(), Limit> {
        if self.state == State::AfterCr && byte != b'\n' {
            self.publish(1, out);
        }
        let at = self.offset;
        let next = at
            .checked_add(1)
            .ok_or(Limit::Offset { start: self.start })?;

        if self.state == State::Prefix {
            if byte == BOM[at as usize] {
                self.offset = next;
                if next == BOM.len() as u64 {
                    self.start = next;
                    self.state = State::FieldStart;
                }
                return Ok(());
            }
            // A partial match is ordinary non-ASCII field data.
            self.state = if at == 0 {
                State::FieldStart
            } else {
                State::Bare
            };
        }

        let state = self.state.advance(byte, self.dialect);
        if state == State::AfterLf {
            let ending = if self.state == State::AfterCr { 2 } else { 1 };
            self.offset = next;
            self.publish(ending, out);
            return Ok(());
        }
        if state == State::FieldStart {
            if self.fields == MAX_FIELDS {
                return Err(Limit::Fields { start: self.start });
            }
            self.fields += 1;
        }
        self.state = state;
        self.offset = next;
        Ok(())
    }

    /// Only call at verified EOF after feeding all input.
    pub fn finish(self, out: &mut Vec<Record>) -> End {
        self.finish_with(&mut |record, _| out.push(record))
    }

    /// At verified EOF report the final complete record and its field count,
    /// including a record without a terminator. A final terminator adds no
    /// further record. Unclosed and over-limit records produce only an error.
    pub fn finish_with(mut self, out: &mut impl FnMut(Record, usize)) -> End {
        if let Some(limit) = self.limit {
            return End::Limit(limit);
        }
        if self.state == State::Quoted {
            return End::Unclosed { start: self.start };
        }
        if self.offset > self.start {
            self.publish(u64::from(self.state == State::AfterCr), out);
        }
        End::Complete
    }

    fn publish(&mut self, ending: u64, out: &mut impl FnMut(Record, usize)) {
        out(
            Record {
                start: self.start,
                end: self.offset - ending,
                next: self.offset,
            },
            self.fields,
        );
        self.start = self.offset;
        self.fields = 1;
        self.state = State::FieldStart;
    }
}
