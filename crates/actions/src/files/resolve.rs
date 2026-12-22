use super::{CheckedFiles, DiskVersion, OpenId, Path, PathBuf};

/// A read-only inspection has a path but no writable binding.
pub struct OpenTarget {
    path: PathBuf,
    version: Option<DiskVersion>,
}

impl OpenTarget {
    pub fn new(path: PathBuf, version: Option<DiskVersion>) -> Self {
        Self { path, version }
    }
    pub fn same_binding(&self, other: &Self) -> bool {
        self.path == other.path
            && match (&self.version, &other.version) {
                (None, None) => true,
                (Some(old), Some(new)) => old.same_capture(new),
                _ => false,
            }
    }
}

impl From<PathBuf> for OpenTarget {
    fn from(path: PathBuf) -> Self {
        Self::new(path, None)
    }
}

pub enum Intent<'a> {
    Open,
    Write { bound: Option<&'a Path> },
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResolveError {
    Ambiguous,
    Exists,
    Write,
}

/// A held object can route an Open after a rename. It never grants a write.
pub struct Resolution<'a> {
    selected: &'a Path,
    tabs: &'a [(OpenId, OpenTarget)],
    intent: Intent<'a>,
}

impl<'a> Resolution<'a> {
    pub fn new(selected: &'a Path, tabs: &'a [(OpenId, OpenTarget)], intent: Intent<'a>) -> Self {
        Self {
            selected,
            tabs,
            intent,
        }
    }
    pub fn execute(self, host: CheckedFiles) -> Result<Option<OpenId>, ResolveError> {
        let Self {
            selected,
            tabs,
            intent,
        } = self;
        let writing = matches!(intent, Intent::Write { .. });
        let direct = matches!(intent,Intent::Write{bound:Some(path)} if path==selected);
        let mut found = None;
        for (id, target) in tabs {
            let bound = if target.path == selected {
                true
            } else {
                match host.same_destination(&target.path, selected) {
                    Ok(same) => same,
                    // Only a new write destination needs proof against every
                    // other writable binding. Inspections have no write claim.
                    Err(_) if writing && !direct && target.version.is_some() => {
                        return Err(ResolveError::Write);
                    }
                    Err(_) => false,
                }
            };
            if !bound {
                // A replacement over our own path must reach the checked
                // writer so that it can present the changed bytes for review.
                if direct {
                    continue;
                }
                let Some(version) = &target.version else {
                    continue;
                };
                match host.same_object(version, selected) {
                    Ok(false) => continue,
                    Ok(true) if writing => return Err(ResolveError::Exists),
                    Ok(true) => (),
                    Err(_) if writing => return Err(ResolveError::Write),
                    Err(_) => continue,
                }
            }
            if found.is_some() {
                return Err(if writing {
                    ResolveError::Exists
                } else {
                    ResolveError::Ambiguous
                });
            }
            found = Some(*id);
        }
        Ok(found)
    }
}
