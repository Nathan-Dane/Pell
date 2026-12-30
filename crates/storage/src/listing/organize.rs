//! Short-lived worker evidence for organization. Pin at selection or fresh
//! review. Earlier browsing observations cannot prove the identity of a row.
//! Rechecking detects stale plans, but cannot lock out an external rename
//! after the last check. Effects always use the originally held parent.

use super::native::Folder;
use super::{Kind, ListedFile, Root};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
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

// Distinguish a panic before dispatch from one inside an attempted call.
// A panic while checking a successful call can only add a warning.
pub(super) fn guarded<T>(action: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).unwrap_or_else(|payload| {
        // A panic payload can itself panic on drop.
        std::mem::forget(payload);
        Err(io::Error::other("organization interrupted"))
    })
}

/// The selected folder held open for a mutation scope.
#[derive(Clone)]
pub struct RootPin {
    root: Root,
    folder: Arc<Folder>,
}

/// The selected root and each real folder on the way to a destination.
#[derive(Clone)]
pub struct DirectoryPin {
    root: RootPin,
    relative: PathBuf,
    chain: Arc<[Folder]>,
}

/// One reviewed child. This proves object continuity, not unchanged bytes.
#[derive(Clone)]
pub struct SourcePin {
    #[cfg(windows)]
    verified: bool,
    parent: DirectoryPin,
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

impl RootPin {
    /// Display spelling only. Never resolve a later command through it.
    pub fn path(&self) -> &Path {
        &self.root.path
    }

    /// Even choosing the same directory twice gives independent scopes.
    pub fn same_root(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.folder, &other.folder)
    }
}

#[derive(Debug)]
struct FileInheritance;

impl std::fmt::Display for FileInheritance {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("cannot verify access for the new file")
    }
}

impl std::error::Error for FileInheritance {}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn file_access(inspection: io::Result<()>) -> io::Result<()> {
    inspection.map_err(|_| io::Error::new(io::ErrorKind::PermissionDenied, FileInheritance))
}

impl DirectoryPin {
    /// Check the held parent's macOS ACL without relying on the requested
    /// mode. An empty file with inherited access could be uneditable.
    pub fn check_new_file_access(&self) -> io::Result<()> {
        #[cfg(target_os = "macos")]
        {
            file_access(pell_file_metadata::check_file_inheritance(
                self.held_folder(),
            ))
        }
        #[cfg(not(target_os = "macos"))]
        Ok(())
    }

    pub fn file_access_refused(error: &io::Error) -> bool {
        error.get_ref().is_some_and(|e| e.is::<FileInheritance>())
    }

    /// Create exclusively without an additional application guard.
    pub fn create_file(&self, name: &OsStr) -> CreateResult<SourcePin> {
        self.create_file_if(name, || Ok(()))
    }

    pub fn create_folder(&self, name: &OsStr) -> CreateResult<()> {
        self.create_folder_if(name, || Ok(()))
    }

    pub(crate) fn root_pin(&self) -> &RootPin {
        &self.root
    }
    pub(crate) fn relative(&self) -> &Path {
        &self.relative
    }
    pub(crate) fn held_folder(&self) -> &Folder {
        self.chain.last().unwrap_or(&self.root.folder)
    }
}

impl SourcePin {
    pub(crate) fn parent(&self) -> &DirectoryPin {
        &self.parent
    }
    pub(crate) fn held_file(&self) -> &File {
        &self.held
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

    pub(super) fn authorize_file(
        inspection: io::Result<()>,
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        inspection?;
        authorize()
    }

    // Both rustix calls return EINTR directly. A second attempt could create
    // another entry or misreport an earlier success as a collision.
    pub(super) fn create_once<T>(
        name: &OsStr,
        mut revalidate: impl FnMut() -> io::Result<()>,
        authorize: impl FnOnce() -> io::Result<()>,
        effect: impl FnOnce() -> rustix::io::Result<T>,
    ) -> CreateResult<T> {
        if let Err(error) = guarded(|| {
            leaf(name)?;
            revalidate()?;
            authorize()
        }) {
            return CreateResult::Refused(error);
        }
        match guarded(|| effect().map_err(io::Error::from)) {
            Ok(result) => CreateResult::Applied {
                result,
                location_unconfirmed: guarded(revalidate).err(),
            },
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                CreateResult::Refused(error)
            }
            Err(error) => CreateResult::OutcomeUnknown(error),
        }
    }

    impl DirectoryPin {
        pub fn revalidate(&self) -> io::Result<()> {
            self.root_pin().revalidate()?;
            let mut parent = self.root.folder.as_ref();
            for (name, held) in names(self.relative())?.zip(self.chain.iter()) {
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
            let file = self.root.child(self.held_folder(), name, expected)?;
            Ok(self.pin_child(name, expected, file))
        }

        /// Create exclusively and retain the actual new file even if its
        /// name changes before a separately authorized open.
        /// Consume the nonblocking guard once after verifying the held parent.
        pub fn create_file_if(
            &self,
            name: &OsStr,
            authorize: impl FnOnce() -> io::Result<()>,
        ) -> CreateResult<SourcePin> {
            create_once(
                name,
                || self.revalidate(),
                || authorize_file(self.check_new_file_access(), authorize),
                || {
                    let file = openat(
                        self.held_folder(),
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
        /// Consume the nonblocking guard once after verifying the held parent.
        pub fn create_folder_if(
            &self,
            name: &OsStr,
            authorize: impl FnOnce() -> io::Result<()>,
        ) -> CreateResult<()> {
            create_once(
                name,
                || self.revalidate(),
                authorize,
                || {
                    mkdirat(
                        self.held_folder(),
                        name,
                        Mode::RWXU | Mode::RWXG | Mode::RWXO,
                    )
                },
            )
        }
    }

    impl SourcePin {
        pub fn revalidate(&self) -> io::Result<()> {
            let name = self.relative.file_name().ok_or_else(not_child_names)?;
            let reached = self.parent.source(name, self.kind)?;
            check(reached.held_file(), native::identity(self.held_file())?)
        }

        /// For a separately authorized open, check the readable descriptor
        /// itself against the pin before handing it to the ordinary reader.
        pub fn listed_file(&self) -> io::Result<ListedFile> {
            if self.kind != Kind::File {
                return Err(io::ErrorKind::Unsupported.into());
            }
            self.revalidate()?;
            let name = self.relative.file_name().ok_or_else(not_child_names)?;
            let parent = self.parent().held_folder().try_clone()?;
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
    fn new_file_rechecks_inheritance_before_consuming_authority() {
        for kind in [
            io::ErrorKind::Unsupported,
            io::ErrorKind::InvalidData,
            io::ErrorKind::Interrupted,
        ] {
            let mut inspections = [Ok(()), Err(kind.into())].into_iter();
            let mut inspect = || file_access(inspections.next().expect("single recheck"));
            inspect().expect("initial access");
            let mut authorized = false;
            let mut created = false;
            let result = unix::create_once(
                OsStr::new("note"),
                || Ok(()),
                || {
                    unix::authorize_file(inspect(), || {
                        authorized = true;
                        Ok(())
                    })
                },
                || {
                    created = true;
                    Ok(())
                },
            );
            assert!(
                matches!(result, CreateResult::Refused(error) if DirectoryPin::file_access_refused(&error))
            );
            assert!(!authorized && !created);
        }
    }

    #[test]
    fn refusal_before_dispatch_skips_the_call() {
        let result = unix::create_once::<()>(
            OsStr::new("new"),
            || Err(io::ErrorKind::Interrupted.into()),
            || panic!("stale parent must prevent authorization"),
            || panic!("stale parent must prevent dispatch"),
        );
        assert!(
            matches!(result, CreateResult::Refused(e) if e.kind() == io::ErrorKind::Interrupted)
        );
    }

    #[test]
    fn creation_panics_keep_the_effect_boundary() {
        let name = OsStr::new("note");
        let denied = unix::create_once(name, || Ok(()), || panic!("guard"), || Ok(()));
        assert!(matches!(denied, CreateResult::Refused(_)));
        let uncertain = unix::create_once::<()>(name, || Ok(()), || Ok(()), || panic!("call"));
        assert!(matches!(uncertain, CreateResult::OutcomeUnknown(_)));
        let mut checked = false;
        let result = unix::create_once(
            name,
            || {
                assert!(!checked, "postcheck");
                checked = true;
                Ok(())
            },
            || Ok(()),
            || Ok(()),
        );
        assert!(matches!(
            result,
            CreateResult::Applied {
                location_unconfirmed: Some(_),
                ..
            }
        ));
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
                || Ok(()),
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
                || Ok(()),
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
    use super::super::{native, not_child_names};
    use super::*;
    use pell_file_metadata::identity;

    type Creation<T> = io::Result<io::Result<(T, Option<io::Error>)>>;

    fn create_once<T, R>(
        mut revalidate: impl FnMut() -> io::Result<()>,
        authorize: impl FnOnce() -> io::Result<()>,
        effect: impl FnOnce() -> Creation<T>,
        retain: impl FnOnce(T, bool) -> R,
    ) -> CreateResult<R> {
        if let Err(error) = guarded(|| {
            revalidate()?;
            authorize()
        }) {
            return CreateResult::Refused(error);
        }
        let attempted = match guarded(|| Ok(effect())) {
            Ok(value) => value,
            Err(error) => return CreateResult::OutcomeUnknown(error),
        };
        match attempted {
            Err(error) => CreateResult::Refused(error),
            Ok(Err(error)) if error.kind() == io::ErrorKind::AlreadyExists => {
                CreateResult::Refused(error)
            }
            Ok(Err(error)) => CreateResult::OutcomeUnknown(error),
            Ok(Ok((held, warning))) => {
                // Check the parent even if verification of the created handle failed.
                let parent_warning = guarded(revalidate).err();
                CreateResult::Applied {
                    result: retain(held, warning.is_none()),
                    location_unconfirmed: warning.or(parent_warning),
                }
            }
        }
    }

    fn same(expected: native::Identity, actual: native::Identity) -> io::Result<()> {
        if actual != expected {
            return Err(io::Error::other("the entry changed since review"));
        }
        Ok(())
    }

    impl Root {
        pub fn pin(&self) -> io::Result<RootPin> {
            let folder = Folder::open_strict(&self.path)?;
            same(self.identity, folder.identity()?)?;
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

        pub fn directory(&self, relative: &Path) -> io::Result<DirectoryPin> {
            self.revalidate()?;
            let mut chain = Vec::new();
            let mut spelling = PathBuf::new();
            for component in relative.components() {
                let std::path::Component::Normal(name) = component else {
                    return Err(not_child_names());
                };
                let parent = chain.last().unwrap_or(self.folder.as_ref());
                chain.push(parent.open_child(name)?);
                spelling.push(name);
            }
            if spelling.as_os_str() != relative.as_os_str() {
                return Err(not_child_names());
            }
            Ok(DirectoryPin {
                root: self.clone(),
                relative: spelling,
                chain: chain.into(),
            })
        }
    }

    impl DirectoryPin {
        pub fn revalidate(&self) -> io::Result<()> {
            let fresh = self.root_pin().directory(self.relative())?;
            for (held, reached) in self.chain.iter().zip(fresh.chain.iter()) {
                same(held.identity()?, reached.identity()?)?;
            }
            Ok(())
        }

        fn pin_child(&self, name: &OsStr, kind: Kind, file: File, verified: bool) -> SourcePin {
            SourcePin {
                verified,
                parent: self.clone(),
                held: Arc::new(file),
                relative: self.relative.join(name),
                kind,
            }
        }

        pub fn source(&self, name: &OsStr, expected: Kind) -> io::Result<SourcePin> {
            self.revalidate()?;
            let parent = self.held_folder();
            let file = match expected {
                Kind::Directory => File::from(parent.open_child(name)?),
                Kind::File => {
                    let file = parent.open_file(name)?;
                    if !parent.same_file_volume(&file)? || !Folder::single_link(&file)? {
                        return Err(io::ErrorKind::Unsupported.into());
                    }
                    file
                }
                _ => return Err(io::ErrorKind::Unsupported.into()),
            };
            identity(&file)?;
            Ok(self.pin_child(name, expected, file, true))
        }

        /// Consume the nonblocking guard once after verifying the held parent.
        pub fn create_file_if(
            &self,
            name: &OsStr,
            authorize: impl FnOnce() -> io::Result<()>,
        ) -> CreateResult<SourcePin> {
            create_once(
                || self.revalidate(),
                authorize,
                || self.held_folder().create_file(name),
                |file, verified| self.pin_child(name, Kind::File, file, verified),
            )
        }

        /// Consume the nonblocking guard once after verifying the held parent.
        pub fn create_folder_if(
            &self,
            name: &OsStr,
            authorize: impl FnOnce() -> io::Result<()>,
        ) -> CreateResult<()> {
            create_once(
                || self.revalidate(),
                authorize,
                || self.held_folder().create_child(name),
                |_, _| (),
            )
        }
    }

    impl SourcePin {
        pub fn revalidate(&self) -> io::Result<()> {
            // A later occupant cannot supply missing creation evidence.
            if !self.verified {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let name = self.relative.file_name().ok_or_else(not_child_names)?;
            let fresh = self.parent().source(name, self.kind)?;
            same(identity(self.held_file())?, identity(fresh.held_file())?)
        }

        pub fn listed_file(&self) -> io::Result<ListedFile> {
            if self.kind != Kind::File {
                return Err(io::ErrorKind::Unsupported.into());
            }
            self.revalidate()?;
            ListedFile::new(
                self.parent.root.root.clone(),
                &self.relative,
                self.parent.held_folder().try_clone()?,
                self.held.try_clone()?,
                identity(&self.held)?,
            )
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use io::ErrorKind::{AlreadyExists, Interrupted, NotFound};

        #[test]
        fn only_a_call_collision_proves_refusal_after_dispatch() {
            for kind in [AlreadyExists, Interrupted] {
                let mut checks = 0;
                let outcome = create_once(
                    || {
                        checks += 1;
                        Ok(())
                    },
                    || Ok(()),
                    || Ok(Err(kind.into())),
                    |_: (), _| (),
                );
                assert_eq!(checks, 1);
                match outcome {
                    CreateResult::Refused(error) if kind == AlreadyExists => {
                        assert_eq!(error.kind(), kind)
                    }
                    CreateResult::OutcomeUnknown(error) if kind == Interrupted => {
                        assert_eq!(error.kind(), kind)
                    }
                    _ => panic!("incorrect classification"),
                }
            }
        }

        #[test]
        fn creation_survives_either_or_both_postcheck_failures() {
            for child_error in [None, Some(AlreadyExists), Some(Interrupted)] {
                for parent_error in [None, Some(NotFound)] {
                    let mut checks = 0;
                    let outcome = create_once(
                        || {
                            checks += 1;
                            if checks == 2
                                && let Some(kind) = parent_error
                            {
                                return Err(kind.into());
                            }
                            Ok(())
                        },
                        || Ok(()),
                        || Ok(Ok((42, child_error.map(io::Error::from)))),
                        |held, verified| (held, verified),
                    );
                    let CreateResult::Applied {
                        result,
                        location_unconfirmed,
                    } = outcome
                    else {
                        panic!("creation succeeded");
                    };
                    assert_eq!(checks, 2);
                    assert_eq!(result, (42, child_error.is_none()));
                    assert_eq!(
                        location_unconfirmed.map(|e| e.kind()),
                        child_error.or(parent_error)
                    );
                }
            }
        }
    }
}

#[cfg(test)]
#[test]
fn revoked_creation_is_terminal_before_dispatch() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().canonicalize()?;
    let parent = Root::open(&path)?.pin()?.directory(Path::new(""))?;
    let denied = || Err(io::Error::from(io::ErrorKind::PermissionDenied));
    assert!(
        matches!(parent.create_file_if(OsStr::new("note"),denied),CreateResult::Refused(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    assert!(
        matches!(parent.create_folder_if(OsStr::new("notes"),denied),CreateResult::Refused(e) if e.kind()==io::ErrorKind::PermissionDenied)
    );
    assert_eq!(std::fs::read_dir(&path)?.count(), 0);
    Ok(())
}
