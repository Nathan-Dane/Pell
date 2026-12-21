//! An immutable history root for a single advancing insertion run.
//! The base is always a plain AVL. Neither history nor reads form a chain.
use super::{Error, Resident, View};
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct TypingRoot {
    // The entire tree when plain, otherwise exactly one sealed packed leaf.
    tree: Resident,
    context: Option<Arc<Context>>,
}

struct Context {
    base: Resident,
    prefix: Extent,
    suffix: Extent,
}

#[derive(Clone, Copy, Default)]
struct Extent {
    bytes: u64,
    units: u64,
}

impl Extent {
    fn of(tree: &Resident) -> Self {
        Self {
            bytes: tree.len(),
            units: tree.summary(),
        }
    }

    fn add(self, other: Self) -> Result<Self, Error> {
        Ok(Self {
            bytes: self.bytes.checked_add(other.bytes).ok_or(Error::Overflow)?,
            units: self.units.checked_add(other.units).ok_or(Error::Overflow)?,
        })
    }

    fn sub(self, other: Self) -> Result<Self, Error> {
        Ok(Self {
            bytes: self
                .bytes
                .checked_sub(other.bytes)
                .ok_or(Error::InvalidRange)?,
            units: self
                .units
                .checked_sub(other.units)
                .ok_or(Error::InvalidRange)?,
        })
    }
}

impl From<Resident> for TypingRoot {
    fn from(tree: Resident) -> Self {
        Self {
            tree,
            context: None,
        }
    }
}

impl TypingRoot {
    // Called only for a nonempty insertion adjacent to the previous insertion
    // recorded by the current history entry. Keep the existing whole-backing
    // and run-length checks in Resident::extend_insertion as the sole policy.
    pub(super) fn extend_insertion(
        &self,
        previous: Range<u64>,
        value: &str,
    ) -> Result<Option<Self>, Error> {
        let (tree, context) = if let Some(context) = &self.context {
            let at = context.prefix.bytes;
            if previous.start < at || previous.end < at {
                return Ok(None);
            }
            let Some(leaf) = self
                .tree
                .extend_insertion(previous.start - at..previous.end - at, value)?
            else {
                return Ok(None);
            };
            (leaf, context.clone())
        } else {
            // Locate the original insertion leaf without rebuilding its path.
            let mut prefix = Extent::default();
            let mut node = &self.tree;
            let mut local = previous;
            while let Some(View::Branch { left, right, .. }) = node.view() {
                let cut = left.len();
                if local.end <= cut {
                    node = left;
                } else if local.start >= cut {
                    prefix = prefix.add(Extent::of(left))?;
                    local = local.start - cut..local.end - cut;
                    node = right;
                } else {
                    return Ok(None);
                }
            }
            let Some(leaf) = node.extend_insertion(local, value)? else {
                return Ok(None);
            };
            let suffix = Extent::of(&self.tree).sub(prefix.add(Extent::of(node))?)?;
            let context = Arc::new(Context {
                base: self.tree.clone(),
                prefix,
                suffix,
            });
            (leaf, context)
        };
        // Prove both logical totals before publishing this root.
        context.prefix.add(Extent::of(&tree))?.add(context.suffix)?;
        Ok(Some(Self {
            tree,
            context: Some(context),
        }))
    }

    // Only the leaf changes, so every retained sibling and AVL height survives.
    // Called once at rollover or before the next unrelated effective edit.
    fn sealed(&self, c: &Context) -> Result<Resident, Error> {
        fn install(base: &Resident, at: u64, leaf: &Resident) -> Result<Resident, Error> {
            match base.view() {
                Some(View::Leaf(_)) if at == 0 => Ok(leaf.clone()),
                Some(View::Branch { left, right, .. }) => {
                    let cut = left.len();
                    if at < cut {
                        Resident::branch(&install(left, at, leaf)?, right)
                    } else {
                        Resident::branch(left, &install(right, at - cut, leaf)?)
                    }
                }
                _ => Err(Error::InvalidRange),
            }
        }
        install(&c.base, c.prefix.bytes, &self.tree)
    }

    pub(super) fn splice(&self, old: Range<u64>, value: &str) -> Result<Self, Error> {
        match &self.context {
            Some(c) => self.sealed(c)?.splice(old, value),
            None => self.tree.splice(old, value),
        }
        .map(Self::from)
    }

    pub(crate) fn len(&self) -> u64 {
        match &self.context {
            None => self.tree.len(),
            Some(c) => c.prefix.bytes + self.tree.len() + c.suffix.bytes,
        }
    }

    #[cfg(test)]
    pub(crate) fn summary(&self) -> u64 {
        match &self.context {
            None => self.tree.summary(),
            Some(c) => c.prefix.units + self.tree.summary() + c.suffix.units,
        }
    }

    #[cfg(test)]
    pub(crate) fn height(&self) -> u8 {
        self.context
            .as_ref()
            .map_or(&self.tree, |c| &c.base)
            .height()
    }

    pub(crate) fn byte_to_utf16(&self, byte: u64) -> Result<u64, Error> {
        self.convert(byte, |e| (e.bytes, e.units), Resident::byte_to_utf16)
    }

    pub(crate) fn utf16_to_byte(&self, units: u64) -> Result<u64, Error> {
        self.convert(units, |e| (e.units, e.bytes), Resident::utf16_to_byte)
    }

    fn convert(
        &self,
        at: u64,
        axes: impl Fn(Extent) -> (u64, u64),
        project: impl Fn(&Resident, u64) -> Result<u64, Error>,
    ) -> Result<u64, Error> {
        let Some(c) = &self.context else {
            return project(&self.tree, at);
        };
        let (start, out_start) = axes(c.prefix);
        if at < start {
            return project(&c.base, at);
        }
        let (size, out_size) = axes(Extent::of(&self.tree));
        if at - start <= size {
            return out_start
                .checked_add(project(&self.tree, at - start)?)
                .ok_or(Error::Overflow);
        }
        let delta = at - start - size;
        if delta > axes(c.suffix).0 {
            return Err(Error::InvalidRange);
        }
        let (old_end, old_out_end) = axes(Extent::of(&c.base).sub(c.suffix)?);
        // Both suffixes have identical coordinates relative to their seams.
        let local = project(&c.base, old_end + delta)?
            .checked_sub(old_out_end)
            .ok_or(Error::InvalidRange)?;
        (out_start + out_size)
            .checked_add(local)
            .ok_or(Error::Overflow)
    }

    pub(crate) fn chunks(&self, range: Range<u64>) -> Result<impl Iterator<Item = &str>, Error> {
        self.parts(range, false, Resident::chunks)
    }

    pub(crate) fn reverse_chunks(
        &self,
        range: Range<u64>,
    ) -> Result<impl Iterator<Item = &str>, Error> {
        self.parts(range, true, Resident::reverse_chunks)
    }

    // Construct all intersecting iterators before returning. Even empty
    // ranges reach a real tree for eager UTF-8 endpoint validation.
    fn parts<'a, I: Iterator<Item = &'a str>>(
        &'a self,
        range: Range<u64>,
        reverse: bool,
        read: impl Fn(&'a Resident, Range<u64>) -> Result<I, Error>,
    ) -> Result<impl Iterator<Item = &'a str>, Error> {
        let mut parts = [None, None, None];
        if let Some(c) = &self.context {
            let Range { start, end } = range;
            if start > end || end > self.len() {
                return Err(Error::InvalidRange);
            }
            let lo = c.prefix.bytes;
            let hi = lo + self.tree.len();
            if start < lo {
                parts[0] = Some(read(&c.base, start..end.min(lo))?);
            }
            if start <= hi && end >= lo {
                parts[1] = Some(read(
                    &self.tree,
                    start.saturating_sub(lo)..end.min(hi) - lo,
                )?);
            }
            if end > hi {
                let old = c.base.len() - c.suffix.bytes;
                parts[2] = Some(read(
                    &c.base,
                    old + start.saturating_sub(hi)..old + (end - hi),
                )?);
            }
            if reverse {
                parts.reverse();
            }
        } else {
            parts[0] = Some(read(&self.tree, range)?);
        }
        Ok(parts.into_iter().flatten().flatten())
    }
}

#[cfg(test)]
mod tests;
