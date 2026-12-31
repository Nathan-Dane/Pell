//! One exclusive move, serialized with saves. Other processes can still
//! replace a name between validation and dispatch. Never try to undo a move.
use super::Version;
use crate::listing::{DirectoryPin, SourcePin};
use std::ffi::OsStr;
use std::io::{self, ErrorKind};
use std::path::PathBuf;

impl Version {
    /// The spelling attached to this capture. This does not check the current
    /// occupant or confer any authority to open or save by name.
    pub fn captured_path(&self) -> &std::path::Path {
        &self.path
    }
}

#[must_use]
#[derive(Debug)]
pub enum Relocation {
    Refused(io::Error),
    OutcomeUnknown {
        old: PathBuf,
        new: PathBuf,
        error: io::Error,
    },
    /// The call reported an error, but checked evidence places the reviewed
    /// entry at the new location. This gives no attribution or undo authority.
    ArrivedAfterError {
        old: PathBuf,
        new: PathBuf,
        /// Same order as the supplied versions. Unresolved bindings stay suspended.
        rebound: Vec<Option<Version>>,
        synced: bool,
    },
    Applied {
        old: PathBuf,
        new: PathBuf,
        /// Same order as the supplied versions. Keep unresolved sessions
        /// intact and suspend their original bindings.
        rebound: Vec<Option<Version>>,
        /// The call succeeded but the reviewed entry's location is uncertain.
        location_unconfirmed: bool,
        /// Both held parents were flushed. No version counts as a save.
        synced: bool,
    },
}

/// Run on local APFS or a supported local Linux or Windows volume under the
/// application's reservation of all affected tabs. Windows accepts files only
/// and always reports `synced = false`.
/// The caller supplies every affected version, including folder descendants.
/// After validation, under the save lock, `authorize` must check the live
/// grant and expiry and consume the plan without blocking or reentering Save.
pub fn relocate(
    source: &SourcePin,
    destination: &DirectoryPin,
    name: &OsStr,
    held: &[&Version],
    authorize: impl FnOnce() -> io::Result<()>,
) -> Relocation {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    return unix::run(source, destination, name, held, authorize);

    #[cfg(windows)]
    return windows::run(source, destination, name, held, authorize);

    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (source, destination, name, held, authorize);
        Relocation::Refused(ErrorKind::Unsupported.into())
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod outcome {
    use super::super::catch_save;
    use super::*;

    pub(super) fn require(condition: bool) -> io::Result<()> {
        if condition {
            Ok(())
        } else {
            Err(io::Error::other("relocation evidence changed"))
        }
    }

    #[derive(PartialEq, Eq, Debug)]
    pub(super) enum Entry {
        Missing,
        Held,
        Other,
    }

    #[derive(PartialEq, Eq, Debug)]
    pub(super) enum Location {
        Old,
        New,
        Uncertain,
    }

    pub(super) fn location(old: Entry, new: Entry) -> Location {
        match (old, new) {
            (Entry::Held, Entry::Missing | Entry::Other) => Location::Old,
            (Entry::Missing | Entry::Other, Entry::Held) => Location::New,
            _ => Location::Uncertain,
        }
    }

    pub(super) enum Effect {
        Refused(io::Error),
        Unknown(io::Error),
        ArrivedAfterError(io::Error),
        Applied(bool),
    }

    #[cfg(unix)]
    pub(super) fn once(
        call: impl FnOnce() -> io::Result<()>,
        observe: impl FnOnce() -> io::Result<Location>,
    ) -> Effect {
        let result = match catch_save(call) {
            Err(error) => return Effect::Unknown(error),
            Ok(result) => result,
        };
        observed(result, observe)
    }

    pub(super) fn observed(
        result: io::Result<()>,
        observe: impl FnOnce() -> io::Result<Location>,
    ) -> Effect {
        let observed = catch_save(observe)
            .and_then(|r| r)
            .unwrap_or(Location::Uncertain);
        match (result, observed) {
            (Ok(()), Location::New) => Effect::Applied(true),
            (Ok(()), _) => Effect::Applied(false),
            (Err(error), Location::New) => Effect::ArrivedAfterError(error),
            (Err(error), Location::Old) => Effect::Refused(error),
            (Err(error), _) => Effect::Unknown(error),
        }
    }

    pub(super) fn finish(
        effect: Effect,
        old: PathBuf,
        new: PathBuf,
        count: usize,
        flush: impl FnOnce() -> bool,
        check: impl FnOnce() -> io::Result<Vec<Option<Version>>>,
    ) -> Relocation {
        let verified = || {
            catch_save(check)
                .and_then(|result| result)
                .and_then(|versions| {
                    require(versions.len() == count)?;
                    Ok(versions)
                })
        };
        match effect {
            Effect::Applied(confirmed) => {
                let synced = flush();
                let rebound = confirmed.then(verified).and_then(Result::ok);
                Relocation::Applied {
                    old,
                    new,
                    synced,
                    location_unconfirmed: rebound.is_none(),
                    rebound: rebound.unwrap_or_else(|| vec![None; count]),
                }
            }
            Effect::ArrivedAfterError(error) => {
                let synced = flush();
                match verified() {
                    Ok(rebound) => Relocation::ArrivedAfterError {
                        old,
                        new,
                        rebound,
                        synced,
                    },
                    Err(_) => Relocation::OutcomeUnknown { old, new, error },
                }
            }
            Effect::Unknown(error) => {
                flush();
                Relocation::OutcomeUnknown { old, new, error }
            }
            Effect::Refused(error) => Relocation::Refused(error),
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::super::{
        Expected, Handle, access, catch_save, check_document, check_reopened, refused_kind,
        serialize,
    };
    use super::outcome::*;
    use super::*;
    use crate::listing::Kind;
    use pell_file_metadata::{Folder, identity};
    use std::fs::File;
    use std::io::Read;
    use std::sync::Arc;

    // Only classify contention after the outcome is known. A sharing
    // violation alone cannot prove that a dispatched move was refused.
    fn classify(result: Relocation) -> Relocation {
        match result {
            Relocation::Refused(error) if matches!(error.raw_os_error(), Some(32 | 33)) => {
                Relocation::Refused(io::Error::new(ErrorKind::ResourceBusy, error))
            }
            other => other,
        }
    }

    fn lookup(parent: &Folder, name: &OsStr, held: &File) -> io::Result<Entry> {
        let file = match parent.open_file(name) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Entry::Missing),
            Err(error) if refused_kind(&error) => return Ok(Entry::Other),
            other => other?,
        };
        require(parent.same_file_volume(&file)?)?;
        Ok(if identity(&file)? == identity(held)? {
            Entry::Held
        } else {
            Entry::Other
        })
    }

    struct Plan<'a> {
        source: &'a SourcePin,
        destination: &'a DirectoryPin,
        from: &'a OsStr,
        to: &'a OsStr,
        old: PathBuf,
        new: PathBuf,
    }

    impl<'a> Plan<'a> {
        fn prepare(
            source: &'a SourcePin,
            destination: &'a DirectoryPin,
            to: &'a OsStr,
        ) -> io::Result<Self> {
            // Excluding writers on a directory cannot protect its descendants.
            if source.kind() != Kind::File {
                return Err(ErrorKind::Unsupported.into());
            }
            let root = source.parent().root_pin();
            let from = source
                .relative()
                .file_name()
                .ok_or(ErrorKind::InvalidInput)?;
            if !root.same_root(destination.root_pin())
                || (from == to && source.parent().relative() == destination.relative())
            {
                return Err(ErrorKind::InvalidInput.into());
            }
            destination.held_folder().check_creation_name(to)?;
            source.revalidate()?;
            destination.revalidate()?;
            Ok(Self {
                source,
                destination,
                from,
                to,
                old: root.path().join(source.relative()),
                new: root.path().join(destination.relative()).join(to),
            })
        }

        fn origin(&self) -> &Folder {
            self.source.parent().held_folder()
        }

        fn target(&self) -> &Folder {
            self.destination.held_folder()
        }

        fn case_alias(&self) -> io::Result<bool> {
            let from = self.from.to_str().ok_or(ErrorKind::InvalidInput)?;
            let to = self.to.to_str().ok_or(ErrorKind::InvalidInput)?;
            Ok(from != to
                && from.to_lowercase() == to.to_lowercase()
                && self.origin().identity()? == self.target().identity()?)
        }

        fn spelling(&self) -> io::Result<Location> {
            require(Folder::single_link(self.source.held_file())?)?;
            // Cloning a Folder shares its enumeration cursor. Start a fresh
            // strict walk and prove it reached the pinned directory.
            let parent = self.source.parent();
            let mut folder = Folder::open_strict(parent.root_pin().path())?;
            for component in parent.relative() {
                folder = folder.open_child(component)?;
            }
            require(folder.identity()? == self.origin().identity()?)?;
            for entry in folder.entries().take(65_536) {
                let name = entry?.name;
                if name == self.from {
                    return Ok(Location::Old);
                }
                if name == self.to {
                    return Ok(Location::New);
                }
            }
            Ok(Location::Uncertain)
        }

        fn ready(&self) -> io::Result<()> {
            match (
                lookup(self.target(), self.to, self.source.held_file())?,
                self.case_alias()?,
            ) {
                (Entry::Missing, false) => (),
                (Entry::Missing | Entry::Held, true) if self.spelling()? == Location::Old => (),
                _ => return Err(ErrorKind::AlreadyExists.into()),
            }
            self.destination.revalidate()?;
            self.source.revalidate()
        }

        fn observe(&self) -> io::Result<Location> {
            let held = self.source.held_file();
            let old = lookup(self.origin(), self.from, held);
            let new = lookup(self.target(), self.to, held);
            let (old, new) = (old?, new?);
            self.source.parent().revalidate()?;
            self.destination.revalidate()?;
            if self.case_alias()? && (old == Entry::Held || new == Entry::Held) {
                let spelling = self.spelling()?;
                return Ok(match spelling {
                    Location::Old if old == Entry::Held => Location::Old,
                    Location::New if new == Entry::Held => Location::New,
                    _ => Location::Uncertain,
                });
            }
            Ok(location(old, new))
        }

        fn check(&self, version: &Version, moved: bool) -> io::Result<()> {
            require(version.path.as_os_str() == self.old.as_os_str())?;
            require(identity(version.parent.as_file())? == self.origin().identity()?)?;
            let held = self.source.held_file();
            require(identity(version.file.as_file())? == identity(held)?)?;
            let (parent, name) = if moved {
                (self.target(), self.to)
            } else {
                (self.origin(), self.from)
            };
            // A fresh reader leaves the open document's cursor untouched.
            // Windows can advance the write time late, even after a flush.
            let file = parent.open_file(name)?;
            require(parent.same_file_volume(&file)? && identity(&file)? == identity(held)?)?;
            let reader = Handle::strict(file)?;
            let len = version.text.len() as u64;
            let check = || {
                let info = check_document(reader.as_file())?;
                require(info.len() == len && access(&info) == version.access)
            };
            check()?;
            let mut bytes = Vec::new();
            reader.as_file().take(len + 1).read_to_end(&mut bytes)?;
            require(bytes == version.text.as_bytes())?;
            check_reopened(&version.file, &reader, Some(&Expected::original(version)))?;
            check()
        }

        fn rebind(&self, held: &[&Version]) -> io::Result<Vec<Option<Version>>> {
            let reached = self.destination.source(self.to, Kind::File)?;
            require(identity(reached.held_file())? == identity(self.source.held_file())?)?;
            if held.is_empty() {
                require(self.observe()? == Location::New)?;
                return Ok(Vec::new());
            }
            let parent = Arc::new(Handle::strict(self.target().try_clone()?.into())?);
            let versions = held
                .iter()
                .map(|&version| {
                    self.check(version, true).ok()?;
                    Some(Version {
                        path: self.new.clone(),
                        parent: Arc::clone(&parent),
                        settled: false,
                        ..version.clone()
                    })
                })
                .collect();
            require(self.observe()? == Location::New)?;
            Ok(versions)
        }
    }

    #[cfg(test)]
    type ObservationHook = fn() -> io::Result<()>;
    #[cfg(test)]
    thread_local! {
        static BEFORE_OBSERVE: std::cell::Cell<Option<ObservationHook>> = const { std::cell::Cell::new(None) };
    }

    pub(super) fn run(
        source: &SourcePin,
        destination: &DirectoryPin,
        name: &OsStr,
        held: &[&Version],
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> Relocation {
        classify(run_checked(source, destination, name, held, authorize))
    }

    fn run_checked(
        source: &SourcePin,
        destination: &DirectoryPin,
        name: &OsStr,
        held: &[&Version],
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> Relocation {
        let prepared = catch_save(|| {
            let save = serialize()?;
            let plan = Plan::prepare(source, destination, name)?;
            let file = plan.origin().open_for_move(plan.from, source.held_file())?;
            for version in held {
                plan.check(version, false)?;
            }
            plan.ready()?;
            Ok((file, save, plan))
        })
        .flatten();
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return Relocation::Refused(error),
        };
        // Drop the move handle before releasing process serialization on
        // every return, including a refusal from the authorization callback.
        let (file, _save, plan) = &prepared;
        let mut dispatched = false;
        let attempt = catch_save(|| {
            file.rename(plan.target(), name, || {
                authorize()?;
                dispatched = true;
                Ok(())
            })
        });
        let effect = match attempt {
            Err(error) if dispatched => Effect::Unknown(error),
            Err(error) | Ok(Err(error)) => return Relocation::Refused(error),
            Ok(Ok(result)) => observed(result, || {
                #[cfg(test)]
                if let Some(check) = BEFORE_OBSERVE.take() {
                    check()?;
                }
                plan.observe()
            }),
        };
        finish(
            effect,
            plan.old.clone(),
            plan.new.clone(),
            held.len(),
            || false,
            || plan.rebind(held),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::listing::Root;
        use crate::save::{create, open_regular, probe, replace, tests as hooks};
        use std::fs;
        use std::io::Write;
        use std::os::windows::fs::OpenOptionsExt;
        use std::path::Path;
        use std::process::{Child, Command};
        use std::time::{Duration, Instant};

        fn fixture(run: impl FnOnce(&Path, DirectoryPin) -> io::Result<()>) -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let base = temp.path().canonicalize()?;
            fs::write(base.join("note"), b"old")?;
            let pin = || {
                let parent = Root::open(&base)?.pin()?.directory(Path::new(""))?;
                parent.source(OsStr::new("note"), Kind::File)?;
                Ok::<_, io::Error>(parent)
            };
            match pin() {
                Err(error) if error.kind() == ErrorKind::Unsupported => {
                    assert!(
                        std::env::var_os("GITHUB_ACTIONS").is_none(),
                        "Windows relocation requires a supported volume in CI"
                    );
                    eprintln!("Skipping Windows relocation on unsupported volume at {base:?}");
                    Ok(())
                }
                other => run(&base, other?),
            }
        }

        fn refused(
            source: &SourcePin,
            target: &DirectoryPin,
            name: &str,
            held: &[&Version],
        ) -> io::Error {
            let mut authorized = false;
            let result = relocate(source, target, OsStr::new(name), held, || {
                authorized = true;
                Ok(())
            });
            assert!(!authorized);
            let Relocation::Refused(error) = result else {
                panic!("expected refusal, got {result:?}");
            };
            error
        }

        fn busy(error: io::Error, code: i32) {
            assert_eq!(error.kind(), ErrorKind::ResourceBusy);
            let native = error.downcast::<io::Error>().expect("native error");
            assert_eq!(native.raw_os_error(), Some(code));
        }

        fn applied(result: Relocation, from: &Path, to: &Path) -> Vec<Option<Version>> {
            let Relocation::Applied {
                old,
                new,
                rebound,
                location_unconfirmed: false,
                synced: false,
            } = result
            else {
                panic!("expected confirmed move without sync, got {result:?}");
            };
            assert_eq!((old.as_path(), new.as_path()), (from, to));
            rebound
        }

        #[test]
        fn rename_closed_file_and_change_only_case() -> io::Result<()> {
            fixture(|base, parent| {
                for (from, to) in [("note", "other"), ("other", "OTHER")] {
                    let source = parent.source(OsStr::new(from), Kind::File)?;
                    let mut authorized = false;
                    let result = relocate(&source, &parent, OsStr::new(to), &[], || {
                        authorized = true;
                        Ok(())
                    });
                    assert!(authorized);
                    assert!(applied(result, &base.join(from), &base.join(to)).is_empty());
                    let names = fs::read_dir(base)?
                        .map(|entry| entry.map(|e| e.file_name()))
                        .collect::<io::Result<Vec<_>>>()?;
                    assert!(matches!(names.as_slice(), [name] if name.as_os_str() == to));
                    assert_eq!(fs::read(base.join(to))?, b"old");
                    let moved = parent.source(OsStr::new(to), Kind::File)?;
                    assert_eq!(identity(source.held_file())?, identity(moved.held_file())?);
                }
                Ok(())
            })
        }

        #[test]
        fn open_marked_file_checks_each_binding_and_rebinds_the_parent() -> io::Result<()> {
            fixture(|base, parent| {
                let old = base.join("note");
                let new = base.join(r"dest\new");
                fs::create_dir(base.join("dest"))?;
                let dest = parent.root_pin().directory(Path::new("dest"))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let unmarked = probe(&old)?;
                pell_file_metadata::create_zone(source.held_file())?.write_all(b"opaque")?;
                refused(&source, &dest, "new", &[&unmarked]);
                let version = probe(&old)?;
                let mut stale = version.clone();
                stale.text = "xyz".into();
                refused(&source, &dest, "new", &[&version, &stale]);
                stale = version.clone();
                stale.access = !version.access;
                refused(&source, &dest, "new", &[&stale]);
                stale = version.clone();
                stale.security = Arc::from([]);
                refused(&source, &dest, "new", &[&stale]);
                let result = relocate(&source, &dest, OsStr::new("new"), &[&version], || Ok(()));
                let rebound = applied(result, &old, &new);
                let [Some(moved)] = rebound.as_slice() else {
                    panic!("expected a rebound version");
                };
                assert!(!old.try_exists()?);
                assert_eq!(moved.captured_path(), new);
                assert!(!moved.is_settled() && moved.same_held(&version)?);
                assert_eq!(
                    identity(moved.parent.as_file())?,
                    dest.held_folder().identity()?
                );
                assert_eq!(probe(&new)?.zone.as_deref(), Some(&b"opaque"[..]));
                replace(&new, moved, "saved")?;
                assert_eq!(fs::read(new)?, b"saved");
                Ok(())
            })
        }

        #[test]
        fn postcheck_keeps_only_proven_versions_and_classifies_native_errors() -> io::Result<()> {
            fixture(|base, parent| {
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let plan = Plan::prepare(&source, &parent, OsStr::new("new"))?;
                let version = probe(&plan.old)?;
                let mut stale = version.clone();
                stale.zone = Some(Arc::from(&b"unexpected"[..]));
                let denied = || Err(io::Error::from_raw_os_error(5));
                assert!(matches!(
                    observed(denied(), || plan.observe()),
                    Effect::Refused(_)
                ));
                fs::rename(&plan.old, base.join("elsewhere"))?;
                assert!(matches!(
                    observed(denied(), || plan.observe()),
                    Effect::Unknown(_)
                ));
                fs::rename(base.join("elsewhere"), &plan.new)?;
                let effect = observed(denied(), || plan.observe());
                let result = finish(
                    effect,
                    plan.old.clone(),
                    plan.new.clone(),
                    2,
                    || false,
                    || plan.rebind(&[&version, &stale]),
                );
                assert!(matches!(
                    result,
                    Relocation::ArrivedAfterError { rebound, synced: false, .. }
                        if matches!(rebound.as_slice(), [Some(_), None])
                ));
                Ok(())
            })
        }

        #[test]
        fn created_changed_and_unchanged_versions_allow_move() -> io::Result<()> {
            fixture(|base, parent| {
                let path = base.join("created");
                let first = create(&path, "first")?;
                let unchanged = replace(&path, &first, "first")?;
                let source = parent.source(OsStr::new("created"), Kind::File)?;
                let result = relocate(
                    &source,
                    &parent,
                    OsStr::new("second"),
                    &[&first, &unchanged],
                    || Ok(()),
                );
                let second = base.join("second");
                let bindings = applied(result, &path, &second);
                let [Some(a), Some(b)] = bindings.as_slice() else {
                    panic!("both versions must rebind");
                };
                assert!(!a.is_settled() && !b.is_settled());
                let changed = replace(&second, a, "changed")?;
                let source = parent.source(OsStr::new("second"), Kind::File)?;
                let result = relocate(
                    &source,
                    &parent,
                    OsStr::new("third"),
                    &[&changed],
                    || Ok(()),
                );
                let bindings = applied(result, &second, &base.join("third"));
                assert!(matches!(bindings.as_slice(), [Some(v)] if v.text() == "changed"));
                Ok(())
            })
        }

        #[test]
        fn invalid_names_folders_and_collisions_keep_the_tree() -> io::Result<()> {
            fixture(|base, parent| {
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                for name in ["new:stream", "NUL.txt", "new.", "new ", r"a\b", "a/b"] {
                    assert_eq!(
                        refused(&source, &parent, name, &[]).kind(),
                        ErrorKind::InvalidInput
                    );
                }
                fs::create_dir(base.join("dest"))?;
                let dest = parent.root_pin().directory(Path::new("dest"))?;
                for name in ["empty", "full"] {
                    fs::create_dir(base.join(name))?;
                    if name == "full" {
                        fs::write(base.join(name).join("child"), b"child")?;
                    }
                    let folder = parent.source(OsStr::new(name), Kind::Directory)?;
                    for target in [&parent, &dest] {
                        assert_eq!(
                            refused(&folder, target, "new", &[]).kind(),
                            ErrorKind::Unsupported
                        );
                    }
                    folder.revalidate()?;
                }
                assert_eq!(fs::read(base.join(r"full\child"))?, b"child");
                assert_eq!(fs::read_dir(base.join("dest"))?.count(), 0);
                assert!(!base.join("new").try_exists()?);
                fs::write(base.join("taken"), b"keep")?;
                assert_eq!(
                    refused(&source, &parent, "taken", &[]).kind(),
                    ErrorKind::AlreadyExists
                );
                let result = relocate(&source, &parent, OsStr::new("late"), &[], || {
                    fs::write(base.join("late"), b"late")
                });
                assert!(matches!(result, Relocation::Refused(_)));
                assert_eq!(fs::read(base.join("note"))?, b"old");
                assert_eq!(fs::read(base.join("taken"))?, b"keep");
                assert_eq!(fs::read(base.join("late"))?, b"late");
                Ok(())
            })
        }

        #[test]
        fn changed_source_or_parent_refuses_before_permission() -> io::Result<()> {
            fixture(|base, parent| {
                let path = base.join("note");
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                fs::rename(&path, base.join("original"))?;
                fs::write(&path, b"old")?;
                refused(&source, &parent, "new", &[]);
                let fresh = parent.source(OsStr::new("note"), Kind::File)?;
                fs::create_dir(base.join("dest"))?;
                let dest = parent.root_pin().directory(Path::new("dest"))?;
                fs::rename(base.join("dest"), base.join("previous"))?;
                fs::create_dir(base.join("dest"))?;
                refused(&fresh, &dest, "new", &[]);
                fresh.revalidate()?;
                assert_eq!(fs::read(base.join("original"))?, b"old");
                for name in ["new", r"dest\new", r"previous\new"] {
                    assert!(!base.join(name).try_exists()?);
                }
                Ok(())
            })
        }

        #[test]
        fn folder_collision_refuses_rename_and_move_before_permission() -> io::Result<()> {
            fixture(|base, parent| {
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                fs::create_dir(base.join("dest"))?;
                let dest = parent.root_pin().directory(Path::new("dest"))?;
                for target in [&parent, &dest] {
                    let path = base.join(target.relative()).join("taken");
                    fs::create_dir(&path)?;
                    fs::write(path.join("child"), b"keep")?;
                    let folder = target.source(OsStr::new("taken"), Kind::Directory)?;
                    assert_eq!(
                        refused(&source, target, "taken", &[]).kind(),
                        ErrorKind::AlreadyExists
                    );
                    source.revalidate()?;
                    folder.revalidate()?;
                    assert_eq!(fs::read(base.join("note"))?, b"old");
                    assert_eq!(fs::read(path.join("child"))?, b"keep");
                }
                Ok(())
            })
        }

        #[test]
        fn busy_refusals_before_and_after_dispatch_keep_native_errors() -> io::Result<()> {
            fixture(|base, parent| {
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let name = OsStr::new("new");
                let plan = Plan::prepare(&source, &parent, name)?;
                for code in [32, 33] {
                    let denied = || Err(io::Error::from_raw_os_error(code));
                    let before = relocate(&source, &parent, name, &[], denied);
                    let after = classify(finish(
                        observed(denied(), || plan.observe()),
                        plan.old.clone(),
                        plan.new.clone(),
                        0,
                        || false,
                        || plan.rebind(&[]),
                    ));
                    for result in [before, after] {
                        let Relocation::Refused(error) = result else {
                            panic!("expected busy refusal, got {result:?}");
                        };
                        busy(error, code);
                    }
                }
                assert_eq!(fs::read(base.join("note"))?, b"old");
                assert!(!base.join("new").try_exists()?);
                Ok(())
            })
        }

        #[test]
        fn missing_delete_sharing_or_existing_writer_blocks_move() -> io::Result<()> {
            fixture(|base, parent| {
                let path = base.join("note");
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                for writer in [false, true] {
                    let handle = if writer {
                        open_regular(&path, true)?
                    } else {
                        File::options().read(true).share_mode(1 | 2).open(&path)?
                    };
                    busy(refused(&source, &parent, "new", &[]), 32);
                    source.revalidate()?;
                    assert_eq!(fs::read(&path)?, b"old");
                    assert!(!base.join("new").try_exists()?);
                    drop(handle);
                }
                Ok(())
            })
        }

        const LIMIT: Duration = Duration::from_secs(30);
        const POLL: Duration = Duration::from_millis(10);

        // Only the child waits inside an operation. The parent can always
        // terminate it, including on an assertion failure or an I/O error.
        fn pause() -> io::Result<()> {
            let base = PathBuf::from(std::env::var_os("PELL_MOVE_DIR").expect("child fixture"));
            let start = Instant::now();
            fs::create_dir(base.join("ready"))?;
            while !base.join("release").try_exists()? {
                if start.elapsed() >= LIMIT {
                    return Err(ErrorKind::TimedOut.into());
                }
                std::thread::sleep(POLL);
            }
            Ok(())
        }

        #[test]
        #[ignore = "started by the relocation contention tests"]
        fn holder() -> io::Result<()> {
            let Some(dir) = std::env::var_os("PELL_MOVE_DIR") else {
                return Ok(());
            };
            let base = PathBuf::from(dir);
            let path = base.join("note");
            let version = probe(&path)?;
            let step = std::env::var("PELL_MOVE_STEP").expect("child step");
            match step.as_str() {
                "stage" => hooks::BEFORE_STAGE.set(Some(|_| pause())),
                "rename" => hooks::BEFORE_RENAME.set(Some(|_| pause())),
                "settle" => hooks::SYNC.set(|file| {
                    pause()?;
                    file.sync_all()
                }),
                "authorize" | "observe" => {
                    let parent = Root::open(&base)?.pin()?.directory(Path::new(""))?;
                    let source = parent.source(OsStr::new("note"), Kind::File)?;
                    if step == "observe" {
                        BEFORE_OBSERVE.set(Some(pause));
                    }
                    let result = relocate(&source, &parent, OsStr::new("new"), &[&version], || {
                        if step == "authorize" {
                            pause()?;
                            return Err(ErrorKind::PermissionDenied.into());
                        }
                        Ok(())
                    });
                    if step == "authorize" {
                        assert!(
                            matches!(result, Relocation::Refused(e) if e.kind() == ErrorKind::PermissionDenied)
                        );
                    } else {
                        let bindings = applied(result, &path, &base.join("new"));
                        assert!(matches!(bindings.as_slice(), [Some(_)]));
                    }
                    return Ok(());
                }
                _ => panic!("unknown step"),
            }
            assert!(replace(&path, &version, "saved")?.is_settled());
            Ok(())
        }

        struct Holder(Child);

        impl Drop for Holder {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let start = Instant::now();
                while start.elapsed() < LIMIT && matches!(self.0.try_wait(), Ok(None)) {
                    std::thread::sleep(POLL);
                }
            }
        }

        fn during(
            base: &Path,
            step: &str,
            check: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<()> {
            let mut child = Holder(
                Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "save::relocate::windows::tests::holder",
                    ])
                    .env("PELL_MOVE_DIR", base)
                    .env("PELL_MOVE_STEP", step)
                    .spawn()?,
            );
            let start = Instant::now();
            while !base.join("ready").try_exists()? {
                if child.0.try_wait()?.is_some() || start.elapsed() >= LIMIT {
                    return Err(io::Error::other("holder did not reach the requested step"));
                }
                std::thread::sleep(POLL);
            }
            check()?;
            assert!(child.0.try_wait()?.is_none());
            fs::create_dir(base.join("release"))?;
            let start = Instant::now();
            while start.elapsed() < LIMIT {
                if let Some(status) = child.0.try_wait()? {
                    assert!(status.success(), "holder failed at {step}: {status}");
                    fs::remove_dir(base.join("ready"))?;
                    fs::remove_dir(base.join("release"))?;
                    return Ok(());
                }
                std::thread::sleep(POLL);
            }
            Err(ErrorKind::TimedOut.into())
        }

        #[test]
        fn move_during_save_checks_the_current_occupant_through_settlement() -> io::Result<()> {
            for step in ["stage", "rename", "settle"] {
                fixture(|base, parent| {
                    let old = base.join("note");
                    let new = base.join("new");
                    let original = parent.source(OsStr::new("note"), Kind::File)?;
                    during(base, step, || {
                        // The only other entry besides the note and ready
                        // signal is the stage immediately before publication.
                        let count = if step == "rename" { 3 } else { 2 };
                        assert_eq!(fs::read_dir(base)?.count(), count);
                        // At settlement the fresh pin must name the published
                        // stage. A stale review would refuse for another reason.
                        let source = parent.source(OsStr::new("note"), Kind::File)?;
                        assert_eq!(
                            identity(source.held_file())? != identity(original.held_file())?,
                            step == "settle"
                        );
                        let expected = if step == "settle" { "saved" } else { "old" };
                        assert_eq!(fs::read_to_string(&old)?, expected);
                        busy(refused(&source, &parent, "new", &[]), 32);
                        source.revalidate()?;
                        assert_eq!(fs::read_to_string(&old)?, expected);
                        assert_eq!(fs::read_dir(base)?.count(), count);
                        assert!(!new.try_exists()?);
                        Ok(())
                    })?;
                    let source = parent.source(OsStr::new("note"), Kind::File)?;
                    let result = relocate(&source, &parent, OsStr::new("new"), &[], || Ok(()));
                    assert!(applied(result, &old, &new).is_empty());
                    assert_eq!(fs::read(new)?, b"saved");
                    assert_eq!(fs::read_dir(base)?.count(), 1);
                    Ok(())
                })?;
            }
            Ok(())
        }

        #[test]
        fn save_during_move_is_excluded_at_the_live_name() -> io::Result<()> {
            for step in ["authorize", "observe"] {
                fixture(|base, _| {
                    let old = base.join("note");
                    let new = base.join("new");
                    let version = probe(&old)?;
                    let (live, missing) = if step == "observe" {
                        (&new, &old)
                    } else {
                        (&old, &new)
                    };
                    // Same directory and object. Model a checked binding at
                    // the moved name without probing it for write access.
                    let binding = Version {
                        path: live.clone(),
                        ..version.clone()
                    };
                    during(base, step, || {
                        assert!(version.same_object(live)?);
                        assert!(!missing.try_exists()?);
                        if step == "observe" {
                            let absent =
                                replace(&old, &version, "saved").expect_err("old name gone");
                            assert_eq!(absent.kind(), ErrorKind::NotFound);
                        }
                        hooks::STAGE_PATH.take();
                        let denied = open_regular(live, true).expect_err("writer excluded");
                        assert_eq!(denied.raw_os_error(), Some(32));
                        let error = replace(live, &binding, "saved").expect_err("move hold");
                        assert_eq!(error.raw_os_error(), Some(32));
                        assert!(hooks::STAGE_PATH.take().as_os_str().is_empty());
                        assert_eq!(fs::read(live)?, b"old");
                        assert!(!missing.try_exists()?);
                        Ok(())
                    })?;
                    drop(open_regular(live, true)?);
                    assert!(replace(live, &binding, "saved")?.is_settled());
                    assert_eq!(fs::read(live)?, b"saved");
                    assert_eq!(fs::read_dir(base)?.count(), 1);
                    Ok(())
                })?;
            }
            Ok(())
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
mod unix {
    use super::super::{
        Handle, Stamp, catch_save, check_document, extended_attributes, lock::Document, serialize,
        stamp,
    };
    use super::outcome::*;
    use super::*;
    use crate::listing::Kind;
    #[cfg(target_os = "macos")]
    use rustix::fs::{AtFlags, fstatfs, statat};
    use rustix::fs::{Mode, OFlags, RenameFlags, renameat_with};
    use std::collections::HashSet;
    use std::fs::File;
    use std::os::unix::{
        ffi::OsStrExt,
        fs::{FileExt, MetadataExt},
    };
    use std::path::Path;
    use std::sync::Arc;

    #[cfg(target_os = "linux")]
    fn local(file: &File) -> io::Result<()> {
        if !super::super::lock::document_volume(file)? {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn local(file: &File) -> io::Result<()> {
        let fs = fstatfs(file)?;
        // A matching device number alone does not establish a local APFS volume.
        let supported = fs.f_flags & libc::MNT_LOCAL as u32 != 0
            && fs.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0");
        if !supported {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(())
    }

    fn same(a: &File, b: &File) -> io::Result<bool> {
        let a = a.metadata()?;
        let b = b.metadata()?;
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    }

    #[cfg(target_os = "linux")]
    fn open_child(parent: &File, name: &OsStr, flags: OFlags) -> rustix::io::Result<File> {
        use rustix::fs::{ResolveFlags, openat2};
        // Match the pins' refusal of bind mounts even on the same device.
        openat2(
            parent,
            name,
            flags | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
        )
        .map(File::from)
    }

    fn open(parent: &File, name: &OsStr, flags: OFlags) -> io::Result<File> {
        #[cfg(target_os = "linux")]
        let file = open_child(parent, name, flags | OFlags::NONBLOCK)?;
        #[cfg(target_os = "macos")]
        let file = {
            let flags = flags | OFlags::CLOEXEC | OFlags::NOFOLLOW;
            File::from(rustix::fs::openat(parent, name, flags, Mode::empty())?)
        };
        if file.metadata()?.dev() != parent.metadata()?.dev() {
            return Err(ErrorKind::CrossesDevices.into());
        }
        Ok(file)
    }

    fn readable(parent: &File) -> io::Result<File> {
        // Reopen the held directory without resolving its absolute path.
        let file = open(parent, OsStr::new("."), OFlags::DIRECTORY | OFlags::RDONLY)?;
        require(same(&file, parent)?)?;
        Ok(file)
    }

    fn sync(parent: &File) -> bool {
        matches!(catch_save(|| readable(parent)?.sync_all()), Ok(Ok(())))
    }

    #[cfg(target_os = "linux")]
    fn lookup(parent: &File, name: &OsStr, held: &File) -> io::Result<Entry> {
        // PATH with NOFOLLOW identifies even a dangling link as occupied.
        match open_child(parent, name, OFlags::PATH) {
            Err(rustix::io::Errno::NOENT) => Ok(Entry::Missing),
            Err(error) => Err(error.into()),
            Ok(file) if same(&file, held)? => Ok(Entry::Held),
            Ok(_) => Ok(Entry::Other),
        }
    }

    #[cfg(target_os = "macos")]
    fn lookup(parent: &File, name: &OsStr, held: &File) -> io::Result<Entry> {
        let stat = match statat(parent, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(Entry::Missing),
            other => other?,
        };
        let expected = rustix::fs::fstat(held)?;
        if (stat.st_dev, stat.st_ino) == (expected.st_dev, expected.st_ino) {
            Ok(Entry::Held)
        } else {
            Ok(Entry::Other)
        }
    }

    struct Plan<'a> {
        source: &'a SourcePin,
        destination: &'a DirectoryPin,
        from: &'a OsStr,
        to: &'a OsStr,
        old: PathBuf,
        new: PathBuf,
    }

    impl<'a> Plan<'a> {
        fn prepare(
            source: &'a SourcePin,
            destination: &'a DirectoryPin,
            to: &'a OsStr,
        ) -> io::Result<Self> {
            let root = source.parent().root_pin();
            let from = source
                .relative()
                .file_name()
                .ok_or(ErrorKind::InvalidInput)?;
            if !root.same_root(destination.root_pin())
                || to.is_empty()
                || to == "."
                || to == ".."
                || to.as_bytes().iter().any(|b| matches!(b, b'/' | 0))
                || (from == to && source.parent().relative() == destination.relative())
            {
                return Err(ErrorKind::InvalidInput.into());
            }
            source.revalidate()?;
            destination.revalidate()?;
            for file in [
                source.parent().held_folder(),
                destination.held_folder(),
                source.held_file(),
            ] {
                local(file)?;
            }
            // Compare actual ancestors, including alternate spellings.
            let mut cursor = root.directory(Path::new(""))?.held_folder().try_clone()?;
            require(!same(&cursor, source.held_file())?)?;
            for component in destination.relative() {
                cursor = open(&cursor, component, OFlags::DIRECTORY | OFlags::RDONLY)?;
                if same(&cursor, source.held_file())? {
                    return Err(ErrorKind::InvalidInput.into());
                }
            }
            require(same(&cursor, destination.held_folder())?)?;
            Ok(Self {
                source,
                destination,
                from,
                to,
                old: root.path().join(source.relative()),
                new: root.path().join(destination.relative()).join(to),
            })
        }

        fn origin(&self) -> &File {
            self.source.parent().held_folder()
        }
        fn target(&self) -> &File {
            self.destination.held_folder()
        }

        fn case_alias(&self) -> io::Result<bool> {
            Ok(self.from != self.to
                && same(self.origin(), self.target())?
                && match (self.from.to_str(), self.to.to_str()) {
                    (Some(a), Some(b)) => a.to_lowercase() == b.to_lowercase(),
                    _ => self
                        .from
                        .as_bytes()
                        .eq_ignore_ascii_case(self.to.as_bytes()),
                })
        }

        // Two successful lookups may name one directory entry. Require its
        // actual spelling, bounded even in a very large directory.
        fn spelling(&self) -> io::Result<Location> {
            let dir = rustix::fs::Dir::read_from(readable(self.origin())?)?;
            for entry in dir.take(65_536) {
                let entry = entry?;
                let name = entry.file_name().to_bytes();
                if name == self.from.as_bytes() {
                    return Ok(Location::Old);
                }
                if name == self.to.as_bytes() {
                    return Ok(Location::New);
                }
            }
            Ok(Location::Uncertain)
        }

        fn observe(&self) -> io::Result<Location> {
            let held = self.source.held_file();
            let old = lookup(self.origin(), self.from, held)?;
            let new = lookup(self.target(), self.to, held)?;
            self.source.parent().revalidate()?;
            self.destination.revalidate()?;
            if old == Entry::Held
                && new == Entry::Held
                && self.case_alias()?
                && (self.source.kind() == Kind::Directory || held.metadata()?.nlink() == 1)
            {
                return self.spelling();
            }
            Ok(location(old, new))
        }

        fn ready(&self) -> io::Result<()> {
            self.destination.revalidate()?;
            let held = self.source.held_file();
            match lookup(self.target(), self.to, held)? {
                Entry::Missing => (),
                Entry::Held if self.case_alias()? && self.spelling()? == Location::Old => (),
                _ => return Err(ErrorKind::AlreadyExists.into()),
            }
            self.source.revalidate()
        }

        fn dispatch<'b>(
            &'b self,
            rename: impl FnOnce(
                &'b File,
                &'b OsStr,
                &'b File,
                &'b OsStr,
                RenameFlags,
            ) -> rustix::io::Result<()>,
        ) -> io::Result<()> {
            rename(
                self.origin(),
                self.from,
                self.target(),
                self.to,
                RenameFlags::NOREPLACE,
            )?;
            Ok(())
        }
    }

    struct Binding<'a> {
        original: &'a Version,
        suffix: &'a Path,
    }

    impl<'a> Binding<'a> {
        fn new(plan: &Plan<'_>, original: &'a Version) -> io::Result<Self> {
            let suffix = original
                .path
                .strip_prefix(&plan.old)
                .map_err(|_| ErrorKind::InvalidInput)?;
            let direct = suffix.as_os_str().is_empty();
            if direct != (plan.source.kind() == Kind::File) {
                return Err(ErrorKind::InvalidInput.into());
            }
            // Path comparisons normalize interior dots and repeated slashes.
            let exact = if direct {
                plan.old.clone()
            } else {
                plan.old.join(suffix.components().collect::<PathBuf>())
            };
            if exact.as_os_str() != original.path.as_os_str()
                || suffix
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Err(ErrorKind::InvalidInput.into());
            }
            Ok(Self { original, suffix })
        }

        // Descend from the actual held folder on both sides of the move.
        // The absolute spelling is only a label for the resulting version.
        fn reach(&self, plan: &Plan<'_>, moved: bool) -> io::Result<File> {
            let (parent, name) = if self.suffix.as_os_str().is_empty() {
                if moved {
                    // This parent also has to support a future Save's sync.
                    (readable(plan.target())?, plan.to)
                } else {
                    (plan.origin().try_clone()?, plan.from)
                }
            } else {
                let mut parent = readable(plan.source.held_file())?;
                for component in self.suffix.parent().ok_or(ErrorKind::InvalidInput)? {
                    parent = open(&parent, component, OFlags::DIRECTORY | OFlags::RDONLY)?;
                }
                (
                    parent,
                    self.suffix.file_name().ok_or(ErrorKind::InvalidInput)?,
                )
            };
            if (!moved || !self.suffix.as_os_str().is_empty())
                && !same(&parent, self.original.parent.as_file())?
            {
                return Err(ErrorKind::NotFound.into());
            }
            let held = self.original.file.as_file();
            if lookup(&parent, name, held)? != Entry::Held {
                return Err(ErrorKind::NotFound.into());
            }
            Ok(parent)
        }

        fn read(&self, plan: &Plan<'_>, moved: bool) -> io::Result<(Version, Stamp)> {
            let parent = self.reach(plan, moved)?;
            let file = self.original.file.as_file();
            if self.suffix.as_os_str().is_empty() {
                require(same(file, plan.source.held_file())?)?;
            }
            let before = stamp(&check_document(file)?)?;
            require(
                before.access == self.original.access
                    && before.len == self.original.text.len() as u64,
            )?;
            require(extended_attributes(file)? == *self.original.attributes)?;
            let mut buffer = [0; 16 * 1024];
            let mut offset = 0;
            for chunk in self.original.text.as_bytes().chunks(buffer.len()) {
                file.read_exact_at(&mut buffer[..chunk.len()], offset)?;
                require(&buffer[..chunk.len()] == chunk)?;
                offset += chunk.len() as u64;
            }
            require(file.read_at(&mut buffer[..1], offset)? == 0)?;
            require(stamp(&check_document(file)?)? == before)?;
            let path = if !moved {
                self.original.path.clone()
            } else if self.suffix.as_os_str().is_empty() {
                plan.new.clone()
            } else {
                plan.new.join(self.suffix)
            };
            Ok((
                Version {
                    path,
                    settled: false,
                    parent: Arc::new(Handle::from_file(parent)?),
                    ..self.original.clone()
                },
                before,
            ))
        }

        // Recheck the whole batch after the last potentially long read.
        fn verify(&self, plan: &Plan<'_>, moved: bool, expected: &Stamp) -> io::Result<()> {
            self.reach(plan, moved)?;
            require(&stamp(&self.original.file.as_file().metadata()?)? == expected)
        }
    }

    fn validate<'a>(plan: &Plan<'_>, held: &[&'a Version]) -> io::Result<Vec<Binding<'a>>> {
        let bindings = held
            .iter()
            .map(|version| Binding::new(plan, version))
            .collect::<io::Result<Vec<_>>>()?;
        let stamps = bindings
            .iter()
            .map(|binding| binding.read(plan, false).map(|(_, stamp)| stamp))
            .collect::<io::Result<Vec<_>>>()?;
        for (binding, stamp) in bindings.iter().zip(&stamps) {
            binding.verify(plan, false, stamp)?;
        }
        plan.ready()?;
        Ok(bindings)
    }

    fn lock_documents(plan: &Plan<'_>, bindings: &[Binding<'_>]) -> io::Result<Vec<Document>> {
        let mut locked = HashSet::new();
        let mut documents = Vec::new();
        let mut acquire = |parent: &File, name: &OsStr, held: &File| -> io::Result<()> {
            require(lookup(parent, name, held)? == Entry::Held)?;
            // A clone shares the open file description and would not contend
            // independently with another lock on that description.
            let file = open(
                parent,
                name,
                OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY,
            )?;
            require(same(&file, held)?)?;
            let metadata = file.metadata()?;
            require(metadata.is_file())?;
            if locked.insert((metadata.dev(), metadata.ino())) {
                let document =
                    Document::acquire(Handle::from_file(file)?)?.ok_or(ErrorKind::Unsupported)?;
                documents.push(document);
            }
            Ok(())
        };
        if plan.source.kind() == Kind::File {
            acquire(plan.origin(), plan.from, plan.source.held_file())?;
        } else {
            // Only held descendants participate. A closed, untracked file
            // below the folder may still be open for saving in another process.
            for binding in bindings {
                let parent = binding.reach(plan, false)?;
                let name = binding.suffix.file_name().ok_or(ErrorKind::InvalidInput)?;
                acquire(&parent, name, binding.original.file.as_file())?;
            }
        }
        Ok(documents)
    }

    fn recheck_locked(
        plan: &Plan<'_>,
        bindings: &[Binding<'_>],
        documents: Vec<Document>,
    ) -> io::Result<Vec<Document>> {
        for binding in bindings {
            binding.reach(plan, false)?;
        }
        plan.ready()?;
        Ok(documents)
    }

    fn rebind(plan: &Plan<'_>, bindings: &[Binding<'_>]) -> io::Result<Vec<Option<Version>>> {
        let captures: Vec<_> = bindings
            .iter()
            .map(|binding| binding.read(plan, true).ok())
            .collect();
        let versions = bindings
            .iter()
            .zip(captures)
            .map(|(binding, capture)| {
                let (version, stamp) = capture?;
                binding.verify(plan, true, &stamp).ok()?;
                Some(version)
            })
            .collect();
        let reached = plan.destination.source(plan.to, plan.source.kind())?;
        require(same(reached.held_file(), plan.source.held_file())?)?;
        // On a case-insensitive volume the target can still resolve to the
        // held object after the spelling has reverted during verification.
        require(plan.observe()? == Location::New)?;
        Ok(versions)
    }

    fn before<T>(
        prepare: impl FnOnce() -> io::Result<T>,
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> Result<T, Relocation> {
        catch_save(|| {
            let prepared = prepare()?;
            authorize()?;
            Ok(prepared)
        })
        .and_then(|result| result)
        .map_err(Relocation::Refused)
    }

    pub(super) fn run(
        source: &SourcePin,
        destination: &DirectoryPin,
        name: &OsStr,
        held: &[&Version],
        authorize: impl FnOnce() -> io::Result<()>,
    ) -> Relocation {
        let prepared = before(
            || {
                let save = serialize()?;
                let plan = Plan::prepare(source, destination, name)?;
                let bindings = validate(&plan, held)?;
                let documents = lock_documents(&plan, &bindings)?;
                let documents = recheck_locked(&plan, &bindings, documents)?;
                // Tuple fields drop in order, including on authorization refusal.
                Ok((documents, save, plan, bindings))
            },
            authorize,
        );
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(refusal) => return refusal,
        };
        let (_documents, _save, plan, bindings) = &prepared;
        let effect = once(|| plan.dispatch(renameat_with), || plan.observe());
        finish(
            effect,
            plan.old.clone(),
            plan.new.clone(),
            held.len(),
            || sync(plan.origin()) & sync(plan.target()),
            || rebind(plan, bindings),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{listing::Root, save::probe};
        use std::fs;

        fn fixture() -> io::Result<Option<(tempfile::TempDir, PathBuf)>> {
            use std::os::unix::fs::PermissionsExt;
            let temp = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()?;
            let base = temp.path().canonicalize()?;
            #[cfg(target_os = "linux")]
            {
                let folder = File::open(&base)?;
                if !crate::save::lock::document_volume(&folder)? {
                    let kind = rustix::fs::fstatfs(&folder)?.f_type;
                    assert!(
                        std::env::var_os("GITHUB_ACTIONS").is_none(),
                        "cannot run relocation test on filesystem type {kind:#x} in GitHub Actions"
                    );
                    eprintln!("skipping relocation test on filesystem type {kind:#x}");
                    return Ok(None);
                }
            }
            Ok(Some((temp, base)))
        }

        #[test]
        fn dispatch_and_observation_are_single_shot() {
            use Entry::*;
            for (old, new, expected) in [
                (Held, Missing, Location::Old),
                (Missing, Held, Location::New),
                (Held, Held, Location::Uncertain),
                (Other, Held, Location::New),
                (Held, Other, Location::Old),
                (Other, Other, Location::Uncertain),
                (Missing, Other, Location::Uncertain),
                (Other, Missing, Location::Uncertain),
                (Missing, Missing, Location::Uncertain),
            ] {
                let mut calls = 0;
                let mut checks = 0;
                let effect = once(
                    || {
                        calls += 1;
                        Err(ErrorKind::Interrupted.into())
                    },
                    || {
                        checks += 1;
                        Ok(location(old, new))
                    },
                );
                assert_eq!((calls, checks), (1, 1));
                assert!(matches!(
                    (effect, expected),
                    (Effect::Refused(_), Location::Old)
                        | (Effect::ArrivedAfterError(_), Location::New)
                        | (Effect::Unknown(_), Location::Uncertain)
                ));
            }
        }

        #[test]
        fn final_authorization_runs_only_after_validation() {
            let validated = std::cell::Cell::new(false);
            let result = before(
                || {
                    validated.set(true);
                    Ok(())
                },
                || {
                    assert!(validated.get());
                    Err(ErrorKind::PermissionDenied.into())
                },
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::PermissionDenied)
            );
            let result = before::<()>(
                || Err(ErrorKind::InvalidInput.into()),
                || panic!("stale plan"),
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::InvalidInput)
            );
        }

        #[test]
        fn regular_source_is_locked_before_authorization_even_without_a_binding() -> io::Result<()>
        {
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            let path = base.join("note");
            fs::write(&path, b"saved")?;
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("note"), Kind::File)?;
            let plan = Plan::prepare(&source, &parent, OsStr::new("new"))?;
            let observer = fs::OpenOptions::new().read(true).write(true).open(&path)?;
            let observed = std::cell::Cell::new(false);
            let result = before(
                || lock_documents(&plan, &validate(&plan, &[])?),
                || {
                    observed.set(matches!(
                        observer.try_lock(),
                        Err(std::fs::TryLockError::WouldBlock)
                    ));
                    Err(ErrorKind::PermissionDenied.into())
                },
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::PermissionDenied)
            );
            assert!(observed.get());
            assert!(observer.try_lock().is_ok());

            observed.set(false);
            let result = before(
                || lock_documents(&plan, &validate(&plan, &[])?),
                || {
                    observed.set(true);
                    Ok(())
                },
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::ResourceBusy)
            );
            assert!(!observed.get());
            Ok(())
        }

        #[test]
        fn folder_locks_each_held_identity_once_and_releases_on_refusal() -> io::Result<()> {
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            fs::create_dir(base.join("notes"))?;
            let first_path = base.join("notes/first");
            let second_path = base.join("notes/second");
            for path in [&first_path, &second_path] {
                fs::write(path, b"saved")?;
            }
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("notes"), Kind::Directory)?;
            let plan = Plan::prepare(&source, &parent, OsStr::new("archive"))?;
            let first = probe(&first_path)?;
            let recaptured = probe(&first_path)?;
            let second = probe(&second_path)?;
            let bindings = validate(&plan, &[&first, &recaptured, &second])?;
            let first_observer = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&first_path)?;
            let second_observer = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&second_path)?;
            let lock_count = std::cell::Cell::new(0);
            let observed = std::cell::Cell::new(false);
            let result = before(
                || {
                    let documents = lock_documents(&plan, &bindings)?;
                    lock_count.set(documents.len());
                    Ok(documents)
                },
                || {
                    let blocked = |file: &File| {
                        matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock))
                    };
                    observed.set(blocked(&first_observer) && blocked(&second_observer));
                    Err(ErrorKind::PermissionDenied.into())
                },
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::PermissionDenied)
            );
            assert_eq!(lock_count.get(), 2);
            assert!(observed.get());
            assert!(first_observer.try_lock().is_ok());
            assert!(second_observer.try_lock().is_ok());
            first_observer.unlock()?;

            assert!(matches!(
                lock_documents(&plan, &bindings),
                Err(error) if error.kind() == ErrorKind::ResourceBusy
            ));
            assert!(first_observer.try_lock().is_ok());
            Ok(())
        }

        #[test]
        fn mismatch_after_locks_refuses_before_authorization_and_releases_them() -> io::Result<()> {
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            fs::create_dir(base.join("notes"))?;
            let path = base.join("notes/note");
            let other = base.join("notes/other");
            fs::write(&path, b"saved")?;
            fs::write(&other, b"saved")?;
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("notes"), Kind::Directory)?;
            let plan = Plan::prepare(&source, &parent, OsStr::new("archive"))?;
            let note = probe(&path)?;
            let other = probe(&other)?;
            let bindings = validate(&plan, &[&note, &other])?;
            let note_observer = File::open(&path)?;
            let other_observer = File::open(other.captured_path())?;
            let authorized = std::cell::Cell::new(false);
            let acquired = std::cell::Cell::new(false);
            let result = before(
                || {
                    let documents = lock_documents(&plan, &bindings)?;
                    acquired.set(documents.len() == 2);
                    // Script a stale identity at the final descent without changing the tree.
                    let mismatched = Binding {
                        original: &other,
                        suffix: bindings[0].suffix,
                    };
                    recheck_locked(&plan, &[mismatched], documents)
                },
                || {
                    authorized.set(true);
                    Ok(())
                },
            );
            assert!(
                matches!(result, Err(Relocation::Refused(error)) if error.kind() == ErrorKind::NotFound)
            );
            assert!(acquired.get());
            assert!(!authorized.get());
            assert!(note_observer.try_lock().is_ok());
            assert!(other_observer.try_lock().is_ok());
            Ok(())
        }

        #[test]
        fn panics_preserve_the_effect_boundary() {
            assert!(matches!(
                before::<()>(|| panic!("validation"), || Ok(())),
                Err(Relocation::Refused(_))
            ));
            assert!(matches!(
                before(|| Ok(()), || panic!("authorization")),
                Err(Relocation::Refused(_))
            ));
            assert!(matches!(
                once(|| panic!("dispatch"), || panic!("unexpected check")),
                Effect::Unknown(_)
            ));
            assert!(matches!(
                once(|| Ok(()), || panic!("observation")),
                Effect::Applied(false)
            ));
            assert!(matches!(
                once(
                    || Err(ErrorKind::Interrupted.into()),
                    || panic!("observation")
                ),
                Effect::Unknown(_)
            ));
            let result = finish(
                Effect::Applied(true),
                "old".into(),
                "new".into(),
                2,
                || false,
                || panic!("rebind"),
            );
            let Relocation::Applied {
                old,
                new,
                rebound,
                location_unconfirmed,
                synced,
            } = result
            else {
                panic!("success must survive");
            };
            assert_eq!(old, Path::new("old"));
            assert_eq!(new, Path::new("new"));
            assert!(location_unconfirmed && !synced);
            assert_eq!(rebound.len(), 2);
            assert!(rebound.iter().all(Option::is_none));
        }

        #[test]
        fn arrival_after_error_can_lose_confirmation() {
            let result = finish(
                Effect::ArrivedAfterError(ErrorKind::Interrupted.into()),
                "old".into(),
                "new".into(),
                1,
                || true,
                || Err(ErrorKind::NotFound.into()),
            );
            assert!(matches!(
                result,
                Relocation::OutcomeUnknown { old, new, error }
                    if old == Path::new("old") && new == Path::new("new")
                        && error.kind() == ErrorKind::Interrupted
            ));

            let result = finish(
                Effect::Applied(false),
                "old".into(),
                "new".into(),
                1,
                || true,
                || panic!("must not rebind an unconfirmed arrival"),
            );
            assert!(matches!(
                result,
                Relocation::Applied { location_unconfirmed: true, rebound, .. }
                    if matches!(rebound.as_slice(), [None])
            ));
        }

        #[test]
        fn checked_descent_rejects_stale_evidence_and_unrelated_paths() -> io::Result<()> {
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            fs::create_dir_all(base.join("notes/sub"))?;
            let path = base.join("notes/sub/a");
            let sibling = base.join("notes/sub/b");
            for file in [&path, &sibling] {
                fs::write(file, b"saved")?;
            }
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("notes"), Kind::Directory)?;
            // Static fixture. No rename, mount assumptions or live substitutions.
            let plan = Plan {
                source: &source,
                destination: &parent,
                from: OsStr::new("notes"),
                to: OsStr::new("archive"),
                old: base.join("notes"),
                new: base.join("archive"),
            };
            let mut first = probe(&path)?;
            first.settled = true;
            let second = probe(&sibling)?;
            let bindings = validate(&plan, &[&first, &second])?;
            let (rebound, _) = bindings[0].read(&plan, true)?;
            assert_eq!(rebound.path, base.join("archive/sub/a"));
            assert!(rebound.same_held(&first)? && !rebound.is_settled());
            assert!(rebind(&plan, &bindings).is_err()); // destination absent
            let mut stale = second.clone();
            stale.text = "other".into();
            assert!(validate(&plan, &[&first, &stale]).is_err());
            stale = second.clone();
            stale.access.0 ^= 1;
            assert!(validate(&plan, &[&first, &stale]).is_err());
            stale = second.clone();
            stale.parent = Arc::new(Handle::from_file(parent.held_folder().try_clone()?)?);
            assert!(validate(&plan, &[&stale]).is_err());
            for wrong in [
                "notes/sub/a",
                "notes-old/sub/b",
                "notes/../notes/sub/b",
                "notes//sub/b",
            ] {
                stale = second.clone();
                stale.path = base.join(wrong);
                assert!(validate(&plan, &[&stale]).is_err());
            }
            Ok(())
        }

        #[test]
        fn scripted_arrival_rebinds_only_proven_descendants() -> io::Result<()> {
            use std::io::{Seek, SeekFrom};
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            fs::create_dir_all(base.join("archive/sub"))?;
            let path = base.join("archive/sub/note");
            fs::write(&path, b"\xef\xbb\xbftext\r\n")?;
            let direct_path = base.join("archive/direct");
            fs::write(&direct_path, "x".repeat(16 * 1024 + 1))?;
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("archive"), Kind::Directory)?;
            // Model the post-call state without changing the tree.
            let plan = Plan {
                source: &source,
                destination: &parent,
                from: OsStr::new("notes"),
                to: OsStr::new("archive"),
                old: base.join("notes"),
                new: base.join("archive"),
            };
            let mut first = probe(&path)?;
            first.path = base.join("notes/sub/note");
            first.settled = true;
            let mut stale = first.clone();
            stale.text = "different".into();
            let mut direct = probe(&direct_path)?;
            direct.path = base.join("notes/direct");
            let mut shared = direct.file.as_file();
            shared.seek(SeekFrom::Start(7))?;
            let bindings = [
                Binding::new(&plan, &first)?,
                Binding::new(&plan, &stale)?,
                Binding::new(&plan, &direct)?,
            ];
            assert_eq!(plan.observe()?, Location::New);
            let effect = once(|| Err(ErrorKind::Interrupted.into()), || plan.observe());
            let result = finish(
                effect,
                plan.old.clone(),
                plan.new.clone(),
                bindings.len(),
                || false,
                || rebind(&plan, &bindings),
            );
            let Relocation::ArrivedAfterError {
                old,
                new,
                rebound,
                synced,
            } = result
            else {
                panic!("checked arrival after an error must stay neutral");
            };
            assert_eq!(old, plan.old);
            assert_eq!(new, plan.new);
            assert!(!synced);
            let verified = rebound[0].as_ref().expect("verified descendant");
            assert_eq!(verified.path, path);
            assert_eq!(verified.text(), first.text());
            assert!(!verified.is_settled() && verified.same_held(&first)?);
            assert!(rebound[1].is_none());
            let child = rebound[2].as_ref().expect("direct child");
            assert_eq!(child.path, direct_path);
            assert!(Arc::ptr_eq(&child.file, &direct.file));
            assert_eq!(shared.stream_position()?, 7);
            assert!(child.parent.same(&direct.parent)?);
            Ok(())
        }

        #[test]
        fn case_collision_requires_the_held_object() -> io::Result<()> {
            let Some((_temp, base)) = fixture()? else {
                return Ok(());
            };
            fs::write(base.join("note"), b"one")?;
            let root = Root::open(&base)?.pin()?;
            let parent = root.directory(Path::new(""))?;
            let source = parent.source(OsStr::new("note"), Kind::File)?;
            let plan = Plan {
                source: &source,
                destination: &parent,
                from: OsStr::new("note"),
                to: OsStr::new("NOTE"),
                old: base.join("note"),
                new: base.join("NOTE"),
            };
            if !plan.new.try_exists()? {
                fs::write(&plan.new, b"two")?;
                assert_eq!(
                    plan.ready().expect_err("different file").kind(),
                    ErrorKind::AlreadyExists
                );
            } else {
                plan.ready()?;
                assert_eq!(plan.observe()?, Location::Old);
                // Script an earlier success followed by the old spelling.
                // Both lookups reach the same object throughout this fixture.
                let version = probe(&plan.old)?;
                let binding = Binding::new(&plan, &version)?;
                let receipt = finish(
                    Effect::Applied(true),
                    plan.old.clone(),
                    plan.new.clone(),
                    1,
                    || true,
                    || rebind(&plan, &[binding]),
                );
                assert!(matches!(receipt, Relocation::Applied {
                    location_unconfirmed: true, rebound, ..
                } if matches!(rebound.as_slice(), [None])));
            }
            Ok(())
        }

        #[cfg(target_os = "linux")]
        mod linux {
            use super::*;
            use rustix::fs::{XattrFlags, fsetxattr};

            fn applied(receipt: Relocation, from: &Path, to: &Path) -> Vec<Option<Version>> {
                let Relocation::Applied {
                    old,
                    new,
                    rebound,
                    location_unconfirmed: false,
                    synced: true,
                } = receipt
                else {
                    panic!("expected confirmed, synced move, got {receipt:?}");
                };
                assert_eq!(old, from);
                assert_eq!(new, to);
                rebound
            }

            fn refused_before_permission(
                source: &SourcePin,
                target: &DirectoryPin,
                name: &str,
                versions: &[&Version],
            ) -> io::Error {
                let mut authorized = false;
                let result = relocate(source, target, OsStr::new(name), versions, || {
                    authorized = true;
                    Ok(())
                });
                assert!(!authorized);
                let Relocation::Refused(error) = result else {
                    panic!("expected refusal, got {result:?}");
                };
                error
            }

            #[test]
            fn closed_file_keeps_its_identity_and_mark_on_rename() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                let old = base.join("note");
                fs::write(&old, b"saved")?;
                let key = "user.xdg.origin.url";
                fsetxattr(File::open(&old)?, key, b"origin", XattrFlags::CREATE)?;
                let parent = Root::open(&base)?.pin()?.directory(Path::new(""))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let name = if base.join("NOTE").try_exists()? {
                    "renamed"
                } else {
                    "NOTE"
                };
                let new = base.join(name);
                let mut authorized = false;
                let result = relocate(&source, &parent, OsStr::new(name), &[], || {
                    authorized = true;
                    Ok(())
                });
                assert!(authorized);
                assert!(applied(result, &old, &new).is_empty());
                assert!(!old.try_exists()?);
                let file = File::open(&new)?;
                assert!(same(&file, source.held_file())?);
                assert_eq!(fs::read(new)?, b"saved");
                let mut mark = [0; 7];
                assert_eq!(rustix::fs::fgetxattr(file, key, &mut mark[..])?, 6);
                assert_eq!(&mark[..6], b"origin");
                Ok(())
            }

            #[test]
            fn moving_open_file_checks_mark_and_rebinds_parent() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                let old = base.join("note");
                fs::write(&old, b"saved")?;
                fs::create_dir(base.join("dest"))?;
                let root = Root::open(&base)?.pin()?;
                let parent = root.directory(Path::new(""))?;
                let dest = root.directory(Path::new("dest"))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let file = File::open(&old)?;
                let key = "user.xdg.origin.url";
                fsetxattr(&file, key, b"first", XattrFlags::CREATE)?;
                let stale = probe(&old)?;
                fsetxattr(&file, key, b"other", XattrFlags::REPLACE)?;
                refused_before_permission(&source, &dest, "new", &[&stale]);
                let version = probe(&old)?;
                let new = base.join("dest/new");
                let result = relocate(&source, &dest, OsStr::new("new"), &[&version], || Ok(()));
                let rebound = applied(result, &old, &new);
                let [Some(moved)] = rebound.as_slice() else {
                    panic!("missing rebound file");
                };
                assert!(!old.try_exists()?);
                assert_eq!(moved.captured_path(), new);
                assert!(moved.same_held(&version)? && moved.same_object(&new)?);
                assert!(same(moved.parent.as_file(), dest.held_folder())?);
                moved.parent.as_file().sync_all()?;
                assert_eq!(extended_attributes(&file)?, *version.attributes);
                Ok(())
            }

            #[test]
            fn moving_folder_rebinds_open_descendant() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                fs::create_dir_all(base.join("notes/sub"))?;
                let path = base.join("notes/sub/note");
                fs::write(&path, b"saved")?;
                let version = probe(&path)?;
                let root = Root::open(&base)?.pin()?;
                let parent = root.directory(Path::new(""))?;
                let source = parent.source(OsStr::new("notes"), Kind::Directory)?;
                let sub = root.directory(Path::new("notes/sub"))?;
                refused_before_permission(&source, &sub, "archive", &[&version]);
                let result = relocate(&source, &parent, OsStr::new("archive"), &[&version], || {
                    Ok(())
                });
                let rebound = applied(result, &base.join("notes"), &base.join("archive"));
                let [Some(moved)] = rebound.as_slice() else {
                    panic!("missing rebound descendant");
                };
                let new = base.join("archive/sub/note");
                assert!(!path.try_exists()?);
                assert_eq!(moved.captured_path(), new);
                assert!(moved.same_held(&version)? && moved.same_object(&new)?);
                assert!(!moved.is_settled());
                assert_eq!(fs::read(new)?, b"saved");
                Ok(())
            }

            #[test]
            fn occupied_names_and_late_collision_keep_both_entries() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                fs::write(base.join("note"), b"saved")?;
                fs::write(base.join("taken"), b"keep")?;
                std::os::unix::fs::symlink("missing", base.join("link"))?;
                let parent = Root::open(&base)?.pin()?.directory(Path::new(""))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                for name in ["taken", "link"] {
                    let error = refused_before_permission(&source, &parent, name, &[]);
                    assert_eq!(error.kind(), ErrorKind::AlreadyExists);
                }
                assert_eq!(fs::read_link(base.join("link"))?, Path::new("missing"));
                assert_eq!(fs::read(base.join("taken"))?, b"keep");
                let result = relocate(&source, &parent, OsStr::new("late"), &[], || {
                    fs::write(base.join("late"), b"late arrival")
                });
                assert!(
                    matches!(result, Relocation::Refused(e) if e.kind() == ErrorKind::AlreadyExists)
                );
                assert_eq!(fs::read(base.join("note"))?, b"saved");
                assert_eq!(fs::read(base.join("late"))?, b"late arrival");
                Ok(())
            }

            #[test]
            fn replaced_source_or_destination_refuses_before_permission() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                let path = base.join("note");
                fs::write(&path, b"saved")?;
                fs::create_dir(base.join("dest"))?;
                let root = Root::open(&base)?.pin()?;
                let parent = root.directory(Path::new(""))?;
                let dest = root.directory(Path::new("dest"))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                fs::rename(&path, base.join("original"))?;
                fs::write(&path, b"saved")?;
                refused_before_permission(&source, &dest, "new", &[]);
                let fresh = parent.source(OsStr::new("note"), Kind::File)?;
                fs::rename(base.join("dest"), base.join("old"))?;
                fs::create_dir(base.join("dest"))?;
                refused_before_permission(&fresh, &dest, "new", &[]);
                assert_eq!(fs::read(path)?, b"saved");
                assert!(!base.join("dest/new").try_exists()?);
                assert!(!base.join("old/new").try_exists()?);
                Ok(())
            }

            #[test]
            fn unsupported_exclusive_rename_has_no_fallback() -> io::Result<()> {
                let Some((_temp, base)) = fixture()? else {
                    return Ok(());
                };
                fs::write(base.join("note"), b"saved")?;
                let parent = Root::open(&base)?.pin()?.directory(Path::new(""))?;
                let source = parent.source(OsStr::new("note"), Kind::File)?;
                let plan = Plan::prepare(&source, &parent, OsStr::new("new"))?;
                for code in [libc::ENOSYS, libc::EINVAL, libc::EOPNOTSUPP] {
                    let mut attempts = 0;
                    let effect = once(
                        || {
                            plan.dispatch(|_, _, _, _, flags| {
                                attempts += 1;
                                assert_eq!(flags, RenameFlags::NOREPLACE);
                                Err(rustix::io::Errno::from_raw_os_error(code))
                            })
                        },
                        || plan.observe(),
                    );
                    assert_eq!(attempts, 1);
                    assert!(matches!(effect, Effect::Refused(e) if e.raw_os_error() == Some(code)));
                    source.revalidate()?;
                    assert!(!base.join("new").try_exists()?);
                }
                Ok(())
            }
        }

        #[cfg(target_os = "macos")]
        #[test]
        #[ignore = "requires an isolated private local APFS fixture and explicit relocation clearance"]
        fn relocate_checked_entries_on_private_apfs() -> io::Result<()> {
            use std::io::Write;
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

            fn identity(path: &Path) -> io::Result<(u64, u64)> {
                let metadata = path.symlink_metadata()?;
                assert!(metadata.is_file() || metadata.is_dir());
                Ok((metadata.dev(), metadata.ino()))
            }

            fn private_directory(path: &Path, uid: u32) -> io::Result<(u64, u64)> {
                assert_eq!(path.canonicalize()?, path);
                let metadata = path.symlink_metadata()?;
                assert!(metadata.is_dir());
                assert_eq!((metadata.uid(), metadata.mode() & 0o7777), (uid, 0o700));
                let held = File::from(rustix::fs::open(
                    path,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                )?);
                let opened = held.metadata()?;
                assert_eq!(
                    (opened.dev(), opened.ino()),
                    (metadata.dev(), metadata.ino())
                );
                pell_file_metadata::check_private(&held)?;
                local(&held)?;
                let volume = fstatfs(&held)?;
                assert!(
                    volume
                        .f_mntfromname
                        .map(|c| c as u8)
                        .starts_with(b"/dev/disk")
                );
                Ok((opened.dev(), opened.ino()))
            }

            fn entries(path: &Path, expected: &[&str]) -> io::Result<()> {
                let mut names = fs::read_dir(path)?
                    .map(|entry| entry.map(|entry| entry.file_name()))
                    .collect::<io::Result<Vec<_>>>()?;
                names.sort_unstable();
                let mut expected = expected
                    .iter()
                    .copied()
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>();
                expected.sort_unstable();
                assert_eq!(names, expected, "contents of {}", path.display());
                Ok(())
            }

            let base =
                PathBuf::from(std::env::var_os("PELL_APFS_FIXTURE").expect("private fixture root"));
            let user = std::process::Command::new("/usr/bin/id")
                .arg("-u")
                .output()?;
            assert!(user.status.success() && user.stderr.is_empty());
            let uid = std::str::from_utf8(&user.stdout)
                .expect("numeric uid")
                .trim()
                .parse::<u32>()
                .expect("numeric uid");
            assert_ne!(uid, 0);
            let base_identity = private_directory(&base, uid)?;
            entries(&base, &[])?;

            let mut outer = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(&base)?;
            let root = outer.path().to_owned();
            let outer_identity = private_directory(&root, uid)?;
            assert_eq!(outer_identity.0, base_identity.0);
            entries(&root, &[])?;
            // Validate the exact outer identity before removing it, even on unwind.
            outer.disable_cleanup(true);
            let result = std::panic::catch_unwind(|| -> io::Result<()> {
                let make = |path: &Path, contents: &str| -> io::Result<Version> {
                    let mut file = File::options()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(path)?;
                    let meta = file.metadata()?;
                    assert_eq!(
                        (meta.uid(), meta.dev(), meta.mode() & 0o7777, meta.nlink()),
                        (uid, base_identity.0, 0o600, 1)
                    );
                    pell_file_metadata::check_private(&file)?;
                    file.write_all(contents.as_bytes())?;
                    probe(path)
                };
                let notes = root.join("notes");
                let destination = root.join("destination");
                for dir in [&notes, &destination] {
                    fs::DirBuilder::new().mode(0o700).create(dir)?;
                    assert_eq!(private_directory(dir, uid)?.0, base_identity.0);
                }
                let regular = make(&root.join("regular"), "\u{feff}regular\r\n")?;
                let first = make(&notes.join("first"), "first\n")?;
                let second = make(&notes.join("second"), "second\r\n")?;
                let case = make(&root.join("case-note"), "case\n")?;
                let occupied = make(&root.join("occupied"), "keep these bytes\n")?;
                let pin = Root::open(&root)?.pin()?;
                let origin = pin.directory(Path::new(""))?;
                let target = pin.directory(Path::new("destination"))?;
                let move_checked =
                    |from: &str, kind, to: &str, folder: &DirectoryPin, held: &[&Version]| {
                        let source = origin.source(OsStr::new(from), kind)?;
                        let calls = std::cell::Cell::new(0);
                        let receipt = relocate(&source, folder, OsStr::new(to), held, || {
                            calls.set(calls.get() + 1);
                            Ok(())
                        });
                        Ok::<_, io::Error>((receipt, calls.get()))
                    };
                let applied = |(receipt, calls), old: &Path, new: &Path| {
                    let Relocation::Applied {
                        old: actual_old,
                        new: actual_new,
                        location_unconfirmed: false,
                        synced: true,
                        rebound,
                    } = receipt
                    else {
                        panic!("expected confirmed and synced relocation, got {receipt:?}");
                    };
                    assert_eq!(calls, 1);
                    assert_eq!((actual_old.as_path(), actual_new.as_path()), (old, new));
                    rebound
                };
                let binding = |original: &Version, rebound: &Option<Version>, path: &Path| {
                    let checked = rebound.as_ref().expect("checked binding");
                    assert_eq!(checked.captured_path(), path);
                    assert!(original.same_held(checked)?);
                    assert!(checked.same_object(path)?);
                    assert!(!checked.is_settled());
                    assert_eq!(checked.text(), original.text());
                    assert_eq!(fs::read(path)?, original.text().as_bytes());
                    Ok::<_, io::Error>(())
                };

                let regular_new = destination.join("renamed");
                let rebound = applied(
                    move_checked("regular", Kind::File, "renamed", &target, &[&regular])?,
                    regular.captured_path(),
                    &regular_new,
                );
                assert_eq!(rebound.len(), 1);
                binding(&regular, &rebound[0], &regular_new)?;
                assert!(!regular.captured_path().try_exists()?);
                let saved = crate::save::replace(
                    &regular_new,
                    rebound[0].as_ref().expect("checked binding"),
                    "saved at the new path\n",
                )?;
                assert!(saved.is_settled());
                assert!(saved.same_object(&regular_new)?);
                assert_eq!(fs::read(&regular_new)?, b"saved at the new path\n");
                assert!(!regular.captured_path().try_exists()?);

                let folder_identity = identity(&notes)?;
                let archive = destination.join("archive");
                let rebound = applied(
                    move_checked(
                        "notes",
                        Kind::Directory,
                        "archive",
                        &target,
                        &[&first, &second],
                    )?,
                    &notes,
                    &archive,
                );
                assert_eq!(rebound.len(), 2);
                assert_eq!(identity(&archive)?, folder_identity);
                assert!(!notes.try_exists()?);
                binding(&first, &rebound[0], &archive.join("first"))?;
                binding(&second, &rebound[1], &archive.join("second"))?;
                entries(&archive, &["first", "second"])?;
                entries(&destination, &["archive", "renamed"])?;

                let case_new = root.join("CASE-NOTE");
                let rebound = applied(
                    move_checked("case-note", Kind::File, "CASE-NOTE", &origin, &[&case])?,
                    case.captured_path(),
                    &case_new,
                );
                assert_eq!(rebound.len(), 1);
                binding(&case, &rebound[0], &case_new)?;
                // Directory entries prove exact spelling, including on case-insensitive APFS.
                entries(&root, &["CASE-NOTE", "destination", "occupied"])?;

                let (receipt, calls) = move_checked(
                    "CASE-NOTE",
                    Kind::File,
                    "occupied",
                    &origin,
                    &[rebound[0].as_ref().expect("checked binding")],
                )?;
                assert!(
                    matches!(receipt, Relocation::Refused(error) if error.kind() == ErrorKind::AlreadyExists)
                );
                assert_eq!(calls, 0);
                binding(&case, &rebound[0], &case_new)?;
                assert!(occupied.same_object(occupied.captured_path())?);
                assert_eq!(
                    fs::read(occupied.captured_path())?,
                    occupied.text().as_bytes()
                );
                entries(&root, &["CASE-NOTE", "destination", "occupied"])?;
                Ok(())
            });
            assert_eq!(private_directory(&base, uid)?, base_identity);
            assert_eq!(private_directory(&root, uid)?, outer_identity);
            outer.close()?;
            assert!(!root.try_exists()?);
            assert_eq!(private_directory(&base, uid)?, base_identity);
            entries(&base, &[])?;
            match result {
                Ok(result) => result,
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
    }
}
