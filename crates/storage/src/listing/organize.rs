//! Short-lived worker evidence for organization. Pin at selection or fresh
//! review. Earlier browsing observations cannot prove the identity of a row.
//! Rechecking detects stale plans, but cannot lock out an external rename
//! after the last check. Effects always use the originally held parent.

use super::{Kind, ListedFile, Root};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::{fs::File, sync::Arc};

/// Whether one exclusive creation took effect. Never retry an uncertain call.
#[must_use]
pub enum CreateResult<T> {
    /// Validation failed before dispatch or the name was occupied.
    Refused(io::Error),
    /// The call failed without proving that the name stayed vacant.
    OutcomeUnknown(io::Error),
    Applied {
        result: T,
        /// The held parent could no longer be verified at its reviewed location.
        /// Keep the created entry and report the warning separately.
        location_unconfirmed: Option<io::Error>,
    },
}

/// The selected folder held open for a mutation scope.
#[derive(Clone)]
pub struct RootPin {
    #[cfg(unix)]
    root: Root,
    #[cfg(unix)]
    folder: Arc<File>,
}

/// The selected root and each real folder on the way to a destination.
#[derive(Clone)]
pub struct DirectoryPin {
    #[cfg(unix)]
    root: RootPin,
    #[cfg(unix)]
    relative: PathBuf,
    #[cfg(unix)]
    chain: Arc<[File]>,
}

/// One reviewed child. This proves object continuity, not unchanged bytes.
#[derive(Clone)]
pub struct SourcePin {
    #[cfg(unix)]
    parent: DirectoryPin,
    #[cfg(unix)]
    held: Arc<File>,
    relative: PathBuf,
    kind: Kind,
}

impl SourcePin {
    pub fn relative(&self) -> &Path {
        &self.relative
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }
}

#[cfg(unix)]
mod unix {
    use super::super::{native, not_child_names};
    use super::*;
    use rustix::fs::{Mode, OFlags, mkdirat, openat};
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    // Path::components silently drops interior dots and repeated/trailing
    // separators. Validate the original spelling before any lookup.
    fn leaf(name: &OsStr) -> io::Result<()> {
        if name.is_empty()
            || name == "."
            || name == ".."
            || name.as_bytes().iter().any(|b| matches!(b, b'/' | 0))
        {
            return Err(not_child_names());
        }
        Ok(())
    }

    fn names(relative: &Path) -> io::Result<impl Iterator<Item = &OsStr>> {
        let bytes = relative.as_os_str().as_bytes();
        let parts = bytes
            .split(|b| *b == b'/')
            .skip(usize::from(bytes.is_empty()))
            .map(OsStr::from_bytes);
        parts.clone().try_for_each(leaf)?;
        Ok(parts)
    }

    fn check(file: &File, expected: native::Identity) -> io::Result<()> {
        if native::identity(file)? != expected {
            return Err(io::Error::other("the entry changed since review"));
        }
        Ok(())
    }

    impl Root {
        /// Pin the original absolute selection off the input thread. A link
        /// anywhere in the chosen spelling is ineligible for organization.
        pub fn pin(&self) -> io::Result<RootPin> {
            let below = self
                .path
                .as_os_str()
                .as_bytes()
                .strip_prefix(b"/")
                .ok_or_else(not_child_names)?;
            let mut folder = native::open_root(Path::new("/"))?;
            for name in names(Path::new(OsStr::from_bytes(below)))? {
                folder = native::open_child(&folder, name)?;
            }
            check(&folder, self.identity)?;
            Ok(RootPin {
                root: self.clone(),
                folder: Arc::new(folder),
            })
        }
    }

    impl RootPin {
        pub fn revalidate(&self) -> io::Result<()> {
            self.root.pin().map(drop)
        }

        /// An empty relative path selects the root itself.
        pub fn directory(&self, relative: &Path) -> io::Result<DirectoryPin> {
            let mut chain = Vec::new();
            self.revalidate()?;
            for name in names(relative)? {
                let parent = chain.last().unwrap_or(self.folder.as_ref());
                chain.push(self.child(parent, name, Kind::Directory)?);
            }
            Ok(DirectoryPin {
                root: self.clone(),
                relative: relative.into(),
                chain: chain.into(),
            })
        }

        fn child(&self, parent: &File, name: &OsStr, kind: Kind) -> io::Result<File> {
            let file = open_child(parent, name, kind)?;
            let metadata = file.metadata()?;
            if metadata.dev() != self.root.identity.0 {
                return Err(io::ErrorKind::CrossesDevices.into());
            }
            match kind {
                Kind::Directory if metadata.is_dir() => Ok(file),
                Kind::File if metadata.is_file() && metadata.nlink() == 1 => Ok(file),
                _ => Err(io::ErrorKind::Unsupported.into()),
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn open_child(parent: &File, name: &OsStr, kind: Kind) -> io::Result<File> {
        use rustix::fs::{ResolveFlags, openat2};
        // Also refuse bind mounts on the same device. PATH avoids opening
        // a device for I/O before we know the kind.
        let flags = match kind {
            Kind::Directory => OFlags::DIRECTORY,
            Kind::File => OFlags::empty(),
            _ => return Err(io::ErrorKind::Unsupported.into()),
        };
        Ok(openat2(
            parent,
            name,
            flags | OFlags::PATH | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )?
        .into())
    }

    #[cfg(not(target_os = "linux"))]
    fn open_child(parent: &File, name: &OsStr, kind: Kind) -> io::Result<File> {
        match kind {
            Kind::Directory => native::open_child(parent, name),
            Kind::File => native::open_file(parent, name).map(|(file, _)| file),
            _ => Err(io::ErrorKind::Unsupported.into()),
        }
    }

    // Both rustix calls return EINTR directly. A second attempt could create
    // another entry or misreport an earlier success as a collision.
    pub(super) fn create_once<T>(
        name: &OsStr,
        mut revalidate: impl FnMut() -> io::Result<()>,
        effect: impl FnOnce() -> rustix::io::Result<T>,
    ) -> CreateResult<T> {
        if let Err(error) = leaf(name).and_then(|()| revalidate()) {
            return CreateResult::Refused(error);
        }
        match effect() {
            Ok(result) => CreateResult::Applied {
                result,
                location_unconfirmed: revalidate().err(),
            },
            Err(error @ rustix::io::Errno::EXIST) => CreateResult::Refused(error.into()),
            Err(error) => CreateResult::OutcomeUnknown(error.into()),
        }
    }

    impl DirectoryPin {
        fn folder(&self) -> &File {
            self.chain.last().unwrap_or(&self.root.folder)
        }

        pub fn revalidate(&self) -> io::Result<()> {
            self.root.revalidate()?;
            let mut parent = self.root.folder.as_ref();
            for (name, held) in names(&self.relative)?.zip(self.chain.iter()) {
                let reached = self.root.child(parent, name, Kind::Directory)?;
                check(&reached, native::identity(held)?)?;
                parent = held;
            }
            Ok(())
        }

        fn pin_child(&self, name: &OsStr, kind: Kind, file: File) -> SourcePin {
            SourcePin {
                parent: self.clone(),
                held: Arc::new(file),
                relative: self.relative.join(name),
                kind,
            }
        }

        /// Pin one listed child for fresh review. The root cannot be a source.
        pub fn source(&self, name: &OsStr, expected: Kind) -> io::Result<SourcePin> {
            leaf(name)?;
            self.revalidate()?;
            let file = self.root.child(self.folder(), name, expected)?;
            Ok(self.pin_child(name, expected, file))
        }

        /// Create exclusively and retain the actual new file even if its
        /// name changes before a separately authorized open.
        pub fn create_file(&self, name: &OsStr) -> CreateResult<SourcePin> {
            create_once(
                name,
                || self.revalidate(),
                || {
                    let file = openat(
                        self.folder(),
                        name,
                        OFlags::RDONLY
                            | OFlags::CREATE
                            | OFlags::EXCL
                            | OFlags::CLOEXEC
                            | OFlags::NOFOLLOW,
                        Mode::RUSR | Mode::WUSR,
                    )?;
                    Ok(self.pin_child(name, Kind::File, file.into()))
                },
            )
        }

        /// mkdirat returns no handle. Report creation without attributing
        /// the new identity to a subsequent occupant of the name.
        pub fn create_folder(&self, name: &OsStr) -> CreateResult<()> {
            create_once(
                name,
                || self.revalidate(),
                || mkdirat(self.folder(), name, Mode::RWXU | Mode::RWXG | Mode::RWXO),
            )
        }
    }

    impl SourcePin {
        pub fn revalidate(&self) -> io::Result<()> {
            let name = self.relative.file_name().ok_or_else(not_child_names)?;
            let reached = self.parent.source(name, self.kind)?;
            check(&reached.held, native::identity(&self.held)?)
        }

        /// For a separately authorized open, check the readable descriptor
        /// itself against the pin before handing it to the ordinary reader.
        pub fn listed_file(&self) -> io::Result<ListedFile> {
            if self.kind != Kind::File {
                return Err(io::ErrorKind::Unsupported.into());
            }
            self.revalidate()?;
            let name = self.relative.file_name().ok_or_else(not_child_names)?;
            let parent = self.parent.folder().try_clone()?;
            let (file, identity) = native::open_file(&parent, name)?;
            check(&self.held, identity)?;
            ListedFile::new(
                self.parent.root.root.clone(),
                &self.relative,
                parent,
                file,
                identity,
            )
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use rustix::io::Errno;
    use std::fs;

    #[test]
    fn refusal_before_dispatch_skips_the_call() {
        let result = unix::create_once::<()>(
            OsStr::new("new"),
            || Err(io::ErrorKind::Interrupted.into()),
            || panic!("stale parent must prevent dispatch"),
        );
        assert!(
            matches!(result, CreateResult::Refused(e) if e.kind() == io::ErrorKind::Interrupted)
        );
    }

    #[test]
    fn only_a_collision_proves_refusal_after_dispatch() {
        for error in [Errno::EXIST, Errno::INTR, Errno::IO, Errno::ACCESS] {
            let mut checks = 0;
            let mut calls = 0;
            let result = unix::create_once::<()>(
                OsStr::new("new"),
                || {
                    checks += 1;
                    Ok(())
                },
                || {
                    calls += 1;
                    Err(error)
                },
            );
            assert_eq!((checks, calls), (1, 1));
            match result {
                CreateResult::Refused(e) if error == Errno::EXIST => {
                    assert_eq!(e.kind(), io::ErrorKind::AlreadyExists)
                }
                CreateResult::OutcomeUnknown(e) if error != Errno::EXIST => {
                    assert_eq!(e.raw_os_error(), Some(error.raw_os_error()))
                }
                _ => panic!("incorrect result for {error}"),
            }
        }
    }

    #[test]
    fn success_retains_the_result_even_when_the_location_is_uncertain() {
        for uncertain in [false, true] {
            let mut checks = 0;
            let result = unix::create_once(
                OsStr::new("new"),
                || {
                    checks += 1;
                    if uncertain && checks == 2 {
                        return Err(io::ErrorKind::NotFound.into());
                    }
                    Ok(())
                },
                || Ok(42),
            );
            let CreateResult::Applied {
                result,
                location_unconfirmed,
            } = result
            else {
                panic!("creation succeeded");
            };
            assert_eq!(checks, 2);
            assert_eq!(result, 42);
            assert_eq!(
                location_unconfirmed.map(|e| e.kind()),
                uncertain.then_some(io::ErrorKind::NotFound)
            );
        }
    }

    #[test]
    fn created_file_pin_is_read_only() -> io::Result<()> {
        use rustix::fs::{OFlags, fcntl_getfl};
        let temp = tempfile::tempdir()?;
        let root = Root::open(&temp.path().canonicalize()?)?.pin()?;
        let parent = root.directory(Path::new(""))?;
        let CreateResult::Applied {
            result,
            location_unconfirmed: None,
        } = parent.create_file(OsStr::new("note"))
        else {
            panic!("expected confirmed creation");
        };
        assert_eq!(
            fcntl_getfl(result.held.as_ref())? & OFlags::ACCMODE,
            OFlags::RDONLY
        );
        Ok(())
    }

    // Script a stale observation by pairing held evidence with the spelling
    // of a different fixture. The tree stays fixed throughout each check.
    #[test]
    fn stale_root_ancestor_and_leaf_are_refused() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let base = temp.path().canonicalize()?;
        for path in ["selected/a/b", "selected/other", "replacement"] {
            fs::create_dir_all(base.join(path))?;
        }
        let selected = base.join("selected");
        for name in ["original", "replacement"] {
            fs::write(selected.join("a/b").join(name), b"same bytes")?;
        }
        let root = Root::open(&selected)?.pin()?;
        let mut stale_root = root.clone();
        stale_root.root.path = base.join("replacement");
        assert!(stale_root.directory(Path::new("")).is_err());

        let mut parent = root.directory(Path::new("a/b"))?;
        let mut source = parent.source(OsStr::new("original"), Kind::File)?;
        source.relative = "a/b/replacement".into();
        assert!(source.revalidate().is_err());
        assert!(source.listed_file().is_err());

        // Even a still-matching final parent does not excuse a stale ancestor.
        let other = root.directory(Path::new("other"))?;
        parent.chain = vec![other.chain[0].try_clone()?, parent.chain[1].try_clone()?].into();
        assert!(matches!(
            parent.create_file(OsStr::new("new")),
            CreateResult::Refused(_)
        ));
        assert!(matches!(
            parent.create_folder(OsStr::new("new")),
            CreateResult::Refused(_)
        ));
        assert!(!selected.join("a/b/new").try_exists()?);
        Ok(())
    }
}

#[cfg(windows)]
mod windows {
    use super::*;

    fn unsupported<T>() -> io::Result<T> {
        Err(io::ErrorKind::Unsupported.into())
    }

    impl Root {
        pub fn pin(&self) -> io::Result<RootPin> {
            unsupported()
        }
    }
    impl RootPin {
        pub fn revalidate(&self) -> io::Result<()> {
            unsupported()
        }
        pub fn directory(&self, _: &Path) -> io::Result<DirectoryPin> {
            unsupported()
        }
    }
    impl DirectoryPin {
        pub fn revalidate(&self) -> io::Result<()> {
            unsupported()
        }
        pub fn source(&self, _: &OsStr, _: Kind) -> io::Result<SourcePin> {
            unsupported()
        }
        pub fn create_file(&self, _: &OsStr) -> CreateResult<SourcePin> {
            CreateResult::Refused(io::ErrorKind::Unsupported.into())
        }
        pub fn create_folder(&self, _: &OsStr) -> CreateResult<()> {
            CreateResult::Refused(io::ErrorKind::Unsupported.into())
        }
    }
    impl SourcePin {
        pub fn revalidate(&self) -> io::Result<()> {
            unsupported()
        }
        pub fn listed_file(&self) -> io::Result<ListedFile> {
            unsupported()
        }
    }
}
