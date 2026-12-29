use super::{CheckedFiles, DiskVersion, HeldFile, OpenId, Path, PathBuf};

/// A read-only inspection has a path but no writable binding.
pub struct OpenTarget {
    path: PathBuf,
    version: Option<DiskVersion>,
    reader: Option<super::HeldWindows>,
}

impl OpenTarget {
    pub fn new(path: PathBuf, version: Option<DiskVersion>) -> Self {
        Self {
            path,
            version,
            reader: None,
        }
    }
    pub fn inspection(path: PathBuf, reader: super::HeldWindows) -> Self {
        Self {
            path,
            version: None,
            reader: Some(reader),
        }
    }

    /// The object this item holds, for a route that starts from another held read.
    pub fn held(&self) -> Option<HeldFile<'_>> {
        self.version.as_ref().map(HeldFile::Version)
    }
    pub fn same_binding(&self, other: &Self) -> bool {
        self.path == other.path
            && self.reader.as_ref().map(super::HeldWindows::generation)
                == other.reader.as_ref().map(super::HeldWindows::generation)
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
    EarlierVersion,
    /// An Open matches more than one item.
    Ambiguous,
    /// This item holds the selected file, now under another name.
    Held(OpenId),
    /// More than one item already has the selected file.
    Competing,
    /// The selected file could not be compared with an item that may have it.
    Unverified,
    /// The selected destination itself could not be identified, for example
    /// because it is a link. No open item is at fault.
    Target(std::io::ErrorKind),
}

/// A held object can route an Open after a rename or through a link. It never
/// grants a write.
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
        // Check the choice first, so its own fault is not blamed on a tab.
        if writing && !direct {
            host.check_target(selected)
                .map_err(|error| ResolveError::Target(error.kind()))?;
        }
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
                        return Err(ResolveError::Unverified);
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
                let held = if writing {
                    host.same_object(version, selected)
                } else {
                    host.same_read(version, selected)
                };
                match held {
                    Ok(false) => continue,
                    Ok(true) if writing => return Err(ResolveError::Held(*id)),
                    Ok(true) => (),
                    Err(_) if writing => return Err(ResolveError::Unverified),
                    Err(_) => continue,
                }
            }
            if found.is_some() {
                return Err(if writing {
                    ResolveError::Competing
                } else {
                    ResolveError::Ambiguous
                });
            }
            found = Some(*id);
        }
        Ok(found)
    }
}

#[cfg(test)]
#[test]
fn save_as_refuses_unresolved_open_file_identity() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path().canonicalize()?;
    let bound = dir.join("open");
    let selected = dir.join("selected");
    std::fs::write(&bound, "ours")?;
    std::fs::write(&selected, "theirs")?;
    let host = CheckedFiles::Native;
    let version = host.probe(&bound)?;
    let tabs = [(OpenId::new(), OpenTarget::new(bound.clone(), Some(version)))];
    std::fs::rename(&bound, dir.join("moved"))?;
    std::fs::create_dir(&bound)?;
    assert_eq!(
        Resolution::new(&selected, &tabs, Intent::Write { bound: None }).execute(host),
        Err(ResolveError::Unverified)
    );
    assert_eq!(std::fs::read(selected)?, b"theirs");
    Ok(())
}

#[cfg(all(test, feature = "test-support"))]
#[test]
fn save_as_refuses_mixed_evidence_from_either_comparison() {
    use super::Fixture;
    use std::io::ErrorKind;
    let tabs = [(
        OpenId::new(),
        OpenTarget::new("open".into(), Some(DiskVersion::fixture("ours", 1))),
    )];
    for bound_fails in [true, false] {
        let host = CheckedFiles::Fixture(Fixture {
            same_destination: if bound_fails {
                |_, _| Err(ErrorKind::Unsupported.into())
            } else {
                |_, _| Ok(false)
            },
            same_object: |_, _| Err(ErrorKind::Unsupported.into()),
            probe: |_| panic!("unexpected probe"),
            create: |_, _| panic!("unexpected create"),
            replace: |_, _, _| panic!("unexpected replace"),
        });
        assert_eq!(
            Resolution::new(Path::new("selected"), &tabs, Intent::Write { bound: None })
                .execute(host),
            Err(ResolveError::Unverified)
        );
    }
}

fn claim(found: &mut Option<OpenId>, id: OpenId) -> Result<(), ResolveError> {
    if found.is_some_and(|owner| owner != id) {
        return Err(ResolveError::Ambiguous);
    }
    *found = Some(id);
    Ok(())
}

impl OpenTarget {
    /// Merge current path evidence with the actual bytes' held identity.
    /// A rename can invalidate the path between lookup and loading.
    pub fn loaded_owner(
        &self,
        tabs: &[(OpenId, Self)],
        mut found: Option<OpenId>,
    ) -> Result<Option<OpenId>, ResolveError> {
        let Some(loaded) = &self.version else {
            return Ok(found);
        };
        for (id, tab) in tabs {
            if let Some(other) = &tab.version {
                let same = loaded
                    .version()
                    .and_then(|v| v.same_held(other.version()?))
                    .map_err(|_| ResolveError::Unverified)?;
                if same {
                    claim(&mut found, *id)?;
                }
            }
        }
        Ok(found)
    }

    /// Resolve a checked pin on a worker. No comparison reopens its label.
    pub fn listed_owner(
        pin: &crate::browse::PinnedFile,
        tabs: &[(OpenId, Self)],
    ) -> Result<Option<OpenId>, ResolveError> {
        let mut found = None;
        let mut earlier = false;
        let mut unchecked = false;
        for (id, tab) in tabs {
            let same_name = tab
                .path
                .file_name()
                .zip(pin.label().file_name())
                .is_some_and(|(a, b)| {
                    a.to_string_lossy().to_uppercase() == b.to_string_lossy().to_uppercase()
                });
            let held = match (&tab.version, &tab.reader) {
                (Some(v), _) => v.same_listed(pin),
                (_, Some(r)) => r.reader.same_listed(pin.listed()),
                _ => Ok(false),
            }
            .map_err(|_| ResolveError::Unverified)?;
            if held {
                claim(&mut found, *id)?;
            } else if tab.version.is_some() {
                if tab.path == pin.label()
                    || pin
                        .listed()
                        .same_entry(&tab.path)
                        .or_else(|e| if same_name { Err(e) } else { Ok(false) })
                        .map_err(|_| ResolveError::Unverified)?
                {
                    claim(&mut found, *id)?;
                }
            } else {
                match pin.listed().same_destination(&tab.path) {
                    Ok(true) => earlier = true,
                    Err(_) if same_name => unchecked = true,
                    _ => {}
                }
            }
        }
        if found.is_none() {
            if unchecked {
                return Err(ResolveError::Unverified);
            }
            if earlier {
                return Err(ResolveError::EarlierVersion);
            }
        }
        Ok(found)
    }
}
