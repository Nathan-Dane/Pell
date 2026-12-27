use crate::{
    Dialect, Form, MAX_FIELDS, MoveError, Record, RecordMove, encode, fields, reorder::scan,
    replace,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CellValue {
    pub record: usize,
    pub column: usize,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TableEdit {
    Replace(String),
    /// Strictly increasing (file record, column). Empty missing fields stay absent.
    ReplaceCells(Vec<CellValue>),
    AppendRow,
    AppendColumn,
    InsertRow {
        anchor: usize,
        after: bool,
    },
    InsertColumn(usize),
    DeleteRow(usize),
    DeleteColumn(usize),
}

/// Plan one splice against complete file bytes. Coordinates are file indices,
/// independent of any display order. A missing field is materialized on write.
pub fn edit_table(
    file: &[u8],
    dialect: Dialect,
    selected: (usize, usize),
    edit: &TableEdit,
    mut canceled: impl FnMut() -> bool,
) -> Result<Option<RecordMove>, MoveError> {
    encode("", Form::Bare, dialect).map_err(|_| MoveError::InvalidDialect)?;
    let delimiter = dialect.delimiter;
    let mut width = 0;
    if let TableEdit::Replace(text) = edit {
        let mut target = None;
        let mut ordinal = 0;
        scan(&[file], dialect, &mut canceled, |record, count| {
            if ordinal == selected.0 {
                target = Some((record, count));
            }
            ordinal += 1;
            width = width.max(count);
        })?;
        let column = selected.1;
        let (record, count) = target.ok_or(MoveError::InvalidIndex)?;
        if column >= width {
            return Err(MoveError::InvalidIndex);
        }
        let end = record.end as usize;
        let plan = if column >= count {
            let mut replacement = vec![delimiter; column + 1 - count];
            let encoded =
                encode(text, Form::Bare, dialect).map_err(|_| MoveError::ChangedBoundaries)?;
            replacement.extend_from_slice(encoded.as_bytes());
            RecordMove {
                range: end..end,
                replacement,
            }
        } else {
            let mut row = Vec::new();
            fields(
                &file[record.start as usize..end],
                record.start,
                dialect,
                &mut row,
            )
            .map_err(|_| MoveError::ChangedBoundaries)?;
            let field = &row[column];
            let range = field.range.start as usize..field.range.end as usize;
            let replacement = replace(file, record, field, text, dialect)
                .map_err(|_| MoveError::ChangedBoundaries)?
                .into_bytes();
            if file[range.clone()] == replacement {
                return Ok(None);
            }
            RecordMove { range, replacement }
        };
        return Ok(Some(plan));
    }

    let mut records = Vec::new();
    scan(&[file], dialect, &mut canceled, |record, count| {
        records.push((record, count));
        width = width.max(count);
    })?;
    let last = records.last().ok_or(MoveError::InvalidIndex)?.0;

    // Validate the resulting record boundaries as well as the input. Deletion
    // can expose a BOM or join CR and LF across an otherwise untouched row.
    let mut expected: Vec<_> = records
        .iter()
        .map(|(r, n)| (r.end - r.start, r.next - r.end, *n))
        .collect();
    let plan = match *edit {
        TableEdit::Replace(_) => unreachable!(),
        TableEdit::ReplaceCells(ref cells) => {
            let Some(plan) = bulk(
                file,
                dialect,
                &records,
                width,
                cells,
                &mut expected,
                &mut canceled,
            )?
            else {
                return Ok(None);
            };
            plan
        }
        TableEdit::InsertRow { .. } | TableEdit::AppendRow => {
            let at = match *edit {
                TableEdit::InsertRow { anchor, after } if anchor < records.len() => {
                    anchor + usize::from(after)
                }
                TableEdit::AppendRow => records.len(),
                _ => return Err(MoveError::InvalidIndex),
            };
            let mut body = if width == 1 {
                empty(dialect)?
            } else {
                vec![delimiter; width - 1]
            };
            let ending = |r: Record| &file[r.end as usize..r.next as usize];
            let newline = records[..at]
                .iter()
                .rev()
                .chain(&records[at..])
                .map(|(r, _)| ending(*r))
                .find(|e| !e.is_empty())
                .unwrap_or(b"\n");
            let size = body.len() as u64;
            let position = if at == records.len() {
                expected[at - 1].1 = newline.len() as u64;
                expected.push((size, last.next - last.end, width));
                body.splice(..0, newline.iter().copied());
                last.end
            } else {
                expected.insert(at, (size, newline.len() as u64, width));
                body.extend_from_slice(newline);
                records[at].0.start
            } as usize;
            RecordMove {
                range: position..position,
                replacement: body,
            }
        }
        TableEdit::DeleteRow(i) => {
            if records.len() < 2 || i >= records.len() {
                return Err(MoveError::InvalidIndex);
            }
            let r = records[i].0;
            expected.remove(i);
            let start = if r.end == r.next {
                expected[i - 1].1 = 0;
                records[i - 1].0.end
            } else {
                r.start
            };
            RecordMove {
                range: start as usize..r.next as usize,
                replacement: Vec::new(),
            }
        }
        TableEdit::AppendColumn | TableEdit::InsertColumn(_) | TableEdit::DeleteColumn(_) => {
            let (column, insert) = match *edit {
                TableEdit::AppendColumn => (width, true),
                TableEdit::InsertColumn(c) if c <= width => (c, true),
                TableEdit::DeleteColumn(c) if c < width && width > 1 => (c, false),
                _ => return Err(MoveError::InvalidIndex),
            };
            if insert && width == MAX_FIELDS {
                return Err(MoveError::ChangedBoundaries);
            }
            let mut row = Vec::new();
            let mut plan: Option<RecordMove> = None;
            for (&(record, count), shape) in records.iter().zip(&mut expected) {
                if canceled() {
                    return Err(MoveError::Canceled);
                }
                if count <= column && !(insert && column == width && count == width) {
                    continue;
                }
                let end = record.end as usize;
                row.clear();
                if column < count {
                    fields(
                        &file[record.start as usize..end],
                        record.start,
                        dialect,
                        &mut row,
                    )
                    .map_err(|_| MoveError::ChangedBoundaries)?;
                }
                let range = if insert {
                    shape.0 += 1;
                    shape.2 += 1;
                    let at = row.get(column).map_or(end, |f| f.range.start as usize);
                    at..at
                } else {
                    let field = &row[column].range;
                    let from = field.start as usize - usize::from(column > 0);
                    let to = field.end as usize + usize::from(column == 0 && count > 1);
                    shape.0 -= (to - from) as u64;
                    shape.2 = (count - 1).max(1);
                    from..to
                };
                let splice = plan.get_or_insert_with(|| RecordMove {
                    range: range.start..range.start,
                    replacement: Vec::new(),
                });
                splice
                    .replacement
                    .extend_from_slice(&file[splice.range.end..range.start]);
                splice.range.end = range.end;
                if insert {
                    splice.replacement.push(delimiter);
                } else if shape.0 == 0 {
                    let quoted = empty(dialect)?;
                    shape.0 = quoted.len() as u64;
                    splice.replacement.extend(quoted);
                }
            }
            plan.ok_or(MoveError::InvalidIndex)?
        }
    };
    let mut shapes = expected.into_iter();
    let mut start = records[0].0.start;
    let mut valid = true;
    scan(
        &[
            &file[..plan.range.start],
            &plan.replacement,
            &file[plan.range.end..],
        ],
        dialect,
        &mut canceled,
        |r, n| {
            valid &=
                r.start == start && shapes.next() == Some((r.end - r.start, r.next - r.end, n));
            start = r.next;
        },
    )?;
    if !valid || shapes.next().is_some() {
        return Err(MoveError::ChangedBoundaries);
    }
    Ok(Some(plan))
}

fn empty(dialect: Dialect) -> Result<Vec<u8>, MoveError> {
    encode("", Form::Quoted, dialect)
        .map(|s| s.into_owned().into_bytes())
        .map_err(|_| MoveError::ChangedBoundaries)
}

// Decode each touched record once. The common output scan checks the whole
// splice, including unchanged endings between disjoint writes.
fn bulk(
    file: &[u8],
    dialect: Dialect,
    records: &[(Record, usize)],
    width: usize,
    cells: &[CellValue],
    expected: &mut [(u64, u64, usize)],
    canceled: &mut impl FnMut() -> bool,
) -> Result<Option<RecordMove>, MoveError> {
    let mut plan: Option<RecordMove> = None;
    let mut row = Vec::new();
    let mut previous = None;
    for cell in cells {
        if canceled() {
            return Err(MoveError::Canceled);
        }
        let (r, c) = (cell.record, cell.column);
        if c >= width || previous >= Some((r, c)) {
            return Err(MoveError::InvalidIndex);
        }
        let &(record, count) = records.get(r).ok_or(MoveError::InvalidIndex)?;
        let end = record.end as usize;
        if previous.is_none_or(|(last, _)| last != r) {
            row.clear();
            fields(
                &file[record.start as usize..end],
                record.start,
                dialect,
                &mut row,
            )
            .map_err(|_| MoveError::ChangedBoundaries)?;
        }
        previous = Some((r, c));
        let shape = &mut expected[r];
        let (range, padding, encoded) = if let Some(field) = row.get(c) {
            let encoded =
                crate::encode::encode_field(file, record, field, &cell.text, dialect, count == 1)
                    .map_err(|_| MoveError::ChangedBoundaries)?;
            let range = field.range.start as usize..field.range.end as usize;
            if file[range.clone()] == *encoded.as_bytes() {
                continue;
            }
            (range, 0, encoded)
        } else {
            if cell.text.is_empty() {
                continue;
            }
            let padding = c + 1 - shape.2;
            shape.2 = c + 1;
            let encoded = encode(&cell.text, Form::Bare, dialect)
                .map_err(|_| MoveError::ChangedBoundaries)?;
            (end..end, padding, encoded.into_owned())
        };
        let splice = plan.get_or_insert_with(|| RecordMove {
            range: range.start..range.start,
            replacement: Vec::new(),
        });
        splice
            .replacement
            .extend_from_slice(&file[splice.range.end..range.start]);
        splice.range.end = range.end;
        splice
            .replacement
            .extend(std::iter::repeat_n(dialect.delimiter, padding));
        splice.replacement.extend_from_slice(encoded.as_bytes());
        shape.0 = shape.0 - range.len() as u64 + (padding + encoded.len()) as u64;
    }
    Ok(plan)
}
