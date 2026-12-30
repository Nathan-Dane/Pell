//! Single-use, worker-side duplication of reviewed disk bytes. The clone
//! returns no descriptor. Checking the resulting occupant cannot establish
//! provenance against a concurrent exchange with an indistinguishable file.
//! Never return a binding, remove an occupant or retry the operation.

use super::{CreateResult, SourcePin};
use std::ffi::OsStr;
use std::io;

#[cfg(target_os = "macos")]
pub use apfs::Duplicate;

#[cfg(not(target_os = "macos"))]
pub struct Duplicate {
    _private: (),
}

#[cfg(not(target_os = "macos"))]
impl Duplicate {
    pub fn prepare(_: SourcePin, _: &OsStr) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn revalidate(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    pub fn commit(
        self,
        _: impl FnOnce() -> io::Result<()>,
        _: impl FnMut(u64, u64) -> bool,
    ) -> CreateResult<bool> {
        CreateResult::Refused(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(any(target_os = "macos", test))]
use super::organize::guarded;

#[derive(Debug)]
struct InheritedAccess;

impl std::fmt::Display for InheritedAccess {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("cannot preserve access on the copy")
    }
}
impl std::error::Error for InheritedAccess {}

pub fn access_mismatch(error: &io::Error) -> bool {
    error.get_ref().is_some_and(|e| e.is::<InheritedAccess>())
}

#[cfg(any(target_os = "macos", test))]
fn check_access(source: io::Result<u32>, parent: io::Result<u32>) -> io::Result<()> {
    if matches!((source,parent),(Ok(a),Ok(b)) if a==b) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            InheritedAccess,
        ))
    }
}

#[cfg(any(target_os = "macos", test))]
fn dispatch<T>(
    revalidate: impl FnOnce() -> io::Result<()>,
    attempt: impl FnOnce() -> io::Result<io::Result<()>>,
    pin_copy: impl FnOnce() -> io::Result<T>,
    sync_copy: impl FnOnce(&T) -> io::Result<()>,
    sync_parent: impl FnOnce() -> io::Result<()>,
    verify: impl FnOnce(&T) -> io::Result<()>,
) -> CreateResult<bool> {
    if let Err(error) = guarded(revalidate) {
        return CreateResult::Refused(error);
    }
    let result = match attempt() {
        Ok(result) => result,
        Err(error) => return CreateResult::Refused(error),
    };
    if let Err(error) = result {
        return if error.kind() == io::ErrorKind::AlreadyExists {
            CreateResult::Refused(error)
        } else {
            CreateResult::OutcomeUnknown(error)
        };
    }

    // Neither a failed sync nor a stale binding cancels the other checks.
    let copy = guarded(pin_copy);
    let file_synced = copy
        .as_ref()
        .is_ok_and(|file| guarded(|| sync_copy(file)).is_ok());
    let parent_synced = guarded(sync_parent).is_ok();
    CreateResult::Applied {
        result: file_synced && parent_synced,
        location_unconfirmed: copy.and_then(|file| guarded(|| verify(&file))).err(),
    }
}

#[cfg(target_os = "macos")]
mod apfs {
    use super::*;
    use crate::listing::{Kind, not_child_names};
    use crate::save::check_file;
    use rustix::fs::{
        AtFlags, CloneFlags, fclonefileat, fgetxattr, fgetxattr_query, flistxattr,
        flistxattr_query, fstatfs, statat,
    };
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::ErrorKind;
    use std::os::unix::{
        ffi::OsStrExt,
        fs::{FileExt, MetadataExt},
    };
    use std::time::SystemTime;

    const CHUNK: usize = 16 * 1024;

    pub struct Duplicate {
        source: SourcePin,
        name: CString,
        stamp: Stamp,
    }

    #[derive(PartialEq, Eq)]
    struct Stamp {
        device: u64,
        inode: u64,
        changed: (i64, i64),
        modified: SystemTime,
        len: u64,
        access: (u32, u32, u32, u32),
        attributes: Vec<(CString, Vec<u8>)>,
    }

    fn require(ok: bool) -> io::Result<()> {
        if ok {
            Ok(())
        } else {
            Err(io::Error::other("duplicate evidence changed"))
        }
    }

    // A clone inherits its parent's group and file-inheritable ACL entries.
    // The source itself must belong to this user and carry no extended ACL.
    fn parent_group(file: &File) -> io::Result<u32> {
        pell_file_metadata::check_file_inheritance(file)?;
        Ok(file.metadata()?.gid())
    }

    fn private_group(file: &File) -> io::Result<u32> {
        pell_file_metadata::check_private(file)?;
        Ok(file.metadata()?.gid())
    }

    fn local(file: &File) -> io::Result<()> {
        let fs = fstatfs(file)?;
        if fs.f_flags & libc::MNT_LOCAL as u32 == 0
            || !fs.f_fstypename.map(|c| c as u8).starts_with(b"apfs\0")
        {
            return Err(ErrorKind::Unsupported.into());
        }
        Ok(())
    }

    // Match Save's aggregate budget, including names. A nonempty read buffer
    // distinguishes a value that grew since the query from a second query.
    fn attributes(file: &File) -> io::Result<Vec<(CString, Vec<u8>)>> {
        let count = flistxattr_query(file)?;
        let mut left = (1024usize * 1024)
            .checked_sub(count)
            .ok_or(ErrorKind::Unsupported)?;
        let mut names = vec![0; count.max(1)];
        require(flistxattr(file, names.as_mut_slice())? == count)?;
        let mut result = Vec::new();
        for bytes in names[..count].split_inclusive(|&byte| byte == 0) {
            let name = CStr::from_bytes_with_nul(bytes).map_err(|_| ErrorKind::InvalidData)?;
            if name.is_empty() || result.len() >= 256 {
                return Err(ErrorKind::Unsupported.into());
            }
            let len = fgetxattr_query(file, name)?;
            left = left.checked_sub(len).ok_or(ErrorKind::Unsupported)?;
            let mut value = vec![0; len.max(1)];
            require(fgetxattr(file, name, value.as_mut_slice())? == len)?;
            value.truncate(len);
            result.push((name.to_owned(), value));
        }
        result.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        require(result.windows(2).all(|pair| pair[0].0 != pair[1].0))?;
        Ok(result)
    }

    fn stamp(file: &File) -> io::Result<Stamp> {
        let m = check_file(file)?;
        Ok(Stamp {
            device: m.dev(),
            inode: m.ino(),
            changed: (m.ctime(), m.ctime_nsec()),
            modified: m.modified()?,
            len: m.len(),
            access: (
                m.mode(),
                m.uid(),
                m.gid(),
                std::os::macos::fs::MetadataExt::st_flags(&m),
            ),
            attributes: attributes(file)?,
        })
    }

    // Compare the held files in fixed space. The source stamp spans review,
    // dispatch and the entire comparison. No source bytes enter a review.
    fn compare(
        original: &File,
        copy: &File,
        len: u64,
        mut progress: impl FnMut(u64, u64) -> bool,
    ) -> io::Result<()> {
        let mut offset = 0;
        let mut left = [0; CHUNK];
        let mut right = [0; CHUNK];
        loop {
            if !progress(offset, len) {
                return Err(ErrorKind::Interrupted.into());
            }
            if offset == len {
                break;
            }
            let size = (len - offset).min(CHUNK as u64) as usize;
            original.read_exact_at(&mut left[..size], offset)?;
            copy.read_exact_at(&mut right[..size], offset)?;
            require(left[..size] == right[..size])?;
            offset += size as u64;
        }
        require(
            original.read_at(&mut left[..1], offset)? == 0
                && copy.read_at(&mut right[..1], offset)? == 0,
        )
    }

    impl Duplicate {
        /// Accept one sibling component and a regular local APFS file.
        pub fn prepare(source: SourcePin, name: &OsStr) -> io::Result<Self> {
            if name.is_empty() || name == "." || name == ".." || name.as_bytes().contains(&b'/') {
                return Err(not_child_names());
            }
            let name = CString::new(name.as_bytes()).map_err(|_| not_child_names())?;
            if source.kind() != Kind::File {
                return Err(ErrorKind::Unsupported.into());
            }
            let file = source.held_file();
            local(source.parent().held_folder())?;
            local(file)?;
            source.revalidate()?;
            check_access(
                private_group(file),
                parent_group(source.parent().held_folder()),
            )?;
            let before = stamp(file)?;
            source.revalidate()?;
            let plan = Self {
                source,
                name,
                stamp: before,
            };
            plan.vacant()?;
            Ok(plan)
        }

        fn parent(&self) -> &File {
            self.source.parent().held_folder()
        }

        fn vacant(&self) -> io::Result<()> {
            match statat(
                self.parent(),
                self.name.as_c_str(),
                AtFlags::SYMLINK_NOFOLLOW,
            ) {
                Err(rustix::io::Errno::NOENT) => Ok(()),
                Err(error) => Err(error.into()),
                Ok(_) => Err(ErrorKind::AlreadyExists.into()),
            }
        }

        fn verify_source(&self) -> io::Result<()> {
            let file = self.source.held_file();
            check_access(private_group(file), parent_group(self.parent()))?;
            require(stamp(file)? == self.stamp)?;
            self.source.revalidate()
        }

        fn verify_copy(
            &self,
            pin: &SourcePin,
            progress: impl FnMut(u64, u64) -> bool,
        ) -> io::Result<()> {
            let file = pin.held_file();
            let before = stamp(file)?;
            require(
                before.device == self.stamp.device
                    && before.inode != self.stamp.inode
                    && before.len == self.stamp.len
                    && before.access == self.stamp.access
                    && before.attributes == self.stamp.attributes,
            )?;
            self.verify_source()?;
            compare(self.source.held_file(), file, before.len, progress)?;
            self.verify_source()?;
            require(stamp(file)? == before)?;
            pin.revalidate()
        }

        pub fn revalidate(&self) -> io::Result<()> {
            local(self.parent())?;
            local(self.source.held_file())?;
            self.verify_source()?;
            self.vacant()
        }

        // The final authorizer is the dispatch boundary. Resolve every input
        // before consuming it and make exactly one syscall on success.
        fn clone_once(
            &self,
            authorize: impl FnOnce() -> io::Result<()>,
        ) -> io::Result<io::Result<()>> {
            let source = self.source.held_file();
            let parent = self.parent();
            let name = self.name.as_c_str();
            guarded(authorize)?;
            Ok(guarded(|| {
                fclonefileat(source, parent, name, CloneFlags::NOFOLLOW).map_err(io::Error::from)
            }))
        }

        /// Authorization must be nonblocking. Applied reports both syncs in
        /// the boolean and any unverified binding or contents independently.
        /// Returning false from progress stops only verification, never the clone.
        pub fn commit(
            self,
            authorize: impl FnOnce() -> io::Result<()>,
            progress: impl FnMut(u64, u64) -> bool,
        ) -> CreateResult<bool> {
            dispatch(
                || self.revalidate(),
                || self.clone_once(authorize),
                || {
                    self.source
                        .parent()
                        .source(OsStr::from_bytes(self.name.as_bytes()), Kind::File)
                },
                |copy| copy.held_file().sync_all(),
                || self.parent().sync_all(),
                |copy| self.verify_copy(copy, progress),
            )
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::listing::Root;
        use std::{fs, os::unix::fs::symlink, path::Path};

        fn fixture(run: impl FnOnce(&Path, SourcePin, &[u8]) -> io::Result<()>) -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            let parent = Root::open(&dir)?.pin()?.directory(Path::new(""))?;
            match local(parent.held_folder()) {
                Err(e) if e.kind() == ErrorKind::Unsupported => return Ok(()),
                other => other?,
            }
            let mut bytes = vec![0xff; CHUNK + 3];
            bytes[..6].copy_from_slice(b"\xef\xbb\xbf\0\r\n");
            fs::write(dir.join("source"), &bytes)?;
            run(
                &dir,
                parent.source(OsStr::new("source"), Kind::File)?,
                &bytes,
            )
        }

        #[test]
        fn separate_clone_preserves_binary_bytes_and_attributes() -> io::Result<()> {
            fixture(|dir, source, bytes| {
                use rustix::fs::{XattrFlags, fsetxattr};
                fsetxattr(
                    source.held_file(),
                    "org.pell.fixture",
                    b"sample",
                    XattrFlags::CREATE,
                )?;
                let plan = Duplicate::prepare(source, OsStr::new("copy"))?;
                let CreateResult::Applied {
                    location_unconfirmed: None,
                    ..
                } = plan.commit(|| Ok(()), |_, _| true)
                else {
                    panic!("expected verified clone");
                };
                assert_eq!(fs::read(dir.join("source"))?, bytes);
                assert_eq!(fs::read(dir.join("copy"))?, bytes);
                assert_ne!(
                    fs::metadata(dir.join("source"))?.ino(),
                    fs::metadata(dir.join("copy"))?.ino()
                );
                Ok(())
            })
        }

        #[test]
        fn occupied_and_dangling_names_block_even_the_exclusive_call() -> io::Result<()> {
            fixture(|dir, source, _| {
                fs::write(dir.join("occupied"), b"keep")?;
                symlink("missing", dir.join("dangling"))?;
                for name in ["occupied", "dangling"] {
                    // Model a late collision without changing any live entry.
                    let mut plan = Duplicate::prepare(source.clone(), OsStr::new("free"))?;
                    plan.name = CString::new(name).expect("fixture name");
                    assert_eq!(
                        plan.revalidate().expect_err("occupied").kind(),
                        ErrorKind::AlreadyExists
                    );
                    assert!(plan.clone_once(|| Ok(()))?.is_err());
                }
                assert_eq!(fs::read(dir.join("occupied"))?, b"keep");
                assert_eq!(fs::read_link(dir.join("dangling"))?, Path::new("missing"));
                assert_eq!(
                    fs::symlink_metadata(dir.join("missing"))
                        .expect_err("must stay absent")
                        .kind(),
                    ErrorKind::NotFound
                );
                Ok(())
            })
        }

        #[test]
        fn invalid_components_and_stale_stamp_never_reach_authorization() -> io::Result<()> {
            fixture(|dir, source, _| {
                for name in ["", ".", "..", "a/", "../escape", "/absolute", "a\0b"] {
                    assert!(Duplicate::prepare(source.clone(), OsStr::new(name)).is_err());
                }
                let mut plan = Duplicate::prepare(source, OsStr::new("copy"))?;
                plan.stamp.changed.1 ^= 1;
                let mut authorized = false;
                let result = plan.commit(
                    || {
                        authorized = true;
                        Ok(())
                    },
                    |_, _| true,
                );
                assert!(matches!(result, CreateResult::Refused(_)));
                assert!(!authorized);
                assert!(!dir.join("copy").try_exists()?);
                Ok(())
            })
        }

        #[test]
        fn equal_length_binary_differences_in_a_later_chunk_are_detected() -> io::Result<()> {
            fixture(|dir, source, bytes| {
                let mut other = bytes.to_vec();
                other[CHUNK + 1] ^= 1;
                fs::write(dir.join("other"), other)?;
                let file = File::open(dir.join("other"))?;
                assert!(
                    compare(source.held_file(), &file, bytes.len() as u64, |_, _| true).is_err()
                );
                Ok(())
            })
        }

        #[test]
        fn stopping_verification_keeps_the_complete_copy() -> io::Result<()> {
            fixture(|dir, source, bytes| {
                let plan = Duplicate::prepare(source, OsStr::new("copy"))?;
                let mut stopped = false;
                let result = plan.commit(
                    || Ok(()),
                    |offset, _| {
                        stopped = offset > 0;
                        !stopped
                    },
                );
                assert!(stopped);
                assert!(matches!(
                    result,
                    CreateResult::Applied {
                        location_unconfirmed: Some(_),
                        ..
                    }
                ));
                assert_eq!(fs::read(dir.join("copy"))?, bytes);
                Ok(())
            })
        }

        #[test]
        fn refuses_multiply_linked_sources() -> io::Result<()> {
            let temp = tempfile::tempdir()?;
            let dir = temp.path().canonicalize()?;
            fs::write(dir.join("source"), b"saved")?;
            fs::hard_link(dir.join("source"), dir.join("alias"))?;
            let parent = Root::open(&dir)?.pin()?.directory(Path::new(""))?;
            assert!(parent.source(OsStr::new("source"), Kind::File).is_err());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::ErrorKind;

    fn dispatch<T>(
        revalidate: impl FnOnce() -> io::Result<()>,
        authorize: impl FnOnce() -> io::Result<()>,
        effect: impl FnOnce() -> io::Result<()>,
        pin_copy: impl FnOnce() -> io::Result<T>,
        sync_copy: impl FnOnce(&T) -> io::Result<()>,
        sync_parent: impl FnOnce() -> io::Result<()>,
        verify: impl FnOnce(&T) -> io::Result<()>,
    ) -> CreateResult<bool> {
        super::dispatch(
            revalidate,
            || {
                guarded(authorize)?;
                Ok(guarded(effect))
            },
            pin_copy,
            sync_copy,
            sync_parent,
            verify,
        )
    }

    fn ok() -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn owner_acl_and_inherited_group_must_be_proven() {
        assert!(check_access(Ok(7), Ok(7)).is_ok());
        for (source, parent) in [
            (Ok(7), Ok(8)),
            (Err(io::ErrorKind::PermissionDenied.into()), Ok(7)),
            (Ok(7), Err(io::ErrorKind::Unsupported.into())),
        ] {
            assert!(access_mismatch(
                &check_access(source, parent).expect_err("unproven access")
            ));
        }
    }

    #[test]
    fn stale_review_and_revocation_stop_before_dispatch() {
        for stale in [true, false] {
            let authorized = Cell::new(false);
            let called = Cell::new(false);
            let result = dispatch(
                || {
                    if stale {
                        Err(ErrorKind::NotFound.into())
                    } else {
                        Ok(())
                    }
                },
                || {
                    authorized.set(true);
                    Err(ErrorKind::PermissionDenied.into())
                },
                || {
                    called.set(true);
                    Ok(())
                },
                ok,
                |_| ok(),
                ok,
                |_| ok(),
            );
            assert!(matches!(result, CreateResult::Refused(_)));
            assert_eq!(authorized.get(), !stale);
            assert!(!called.get());
        }
    }

    #[test]
    fn only_a_collision_proves_no_effect() {
        for kind in [
            ErrorKind::AlreadyExists,
            ErrorKind::Interrupted,
            ErrorKind::PermissionDenied,
        ] {
            let calls = Cell::new(0);
            let result = dispatch(
                ok,
                ok,
                || {
                    calls.set(calls.get() + 1);
                    Err(kind.into())
                },
                ok,
                |_| ok(),
                ok,
                |_| ok(),
            );
            assert_eq!(calls.get(), 1);
            match result {
                CreateResult::Refused(e) if kind == ErrorKind::AlreadyExists => {
                    assert_eq!(e.kind(), kind)
                }
                CreateResult::OutcomeUnknown(e) if kind != ErrorKind::AlreadyExists => {
                    assert_eq!(e.kind(), kind)
                }
                _ => panic!("incorrect dispatch outcome"),
            }
        }
    }

    #[test]
    fn verification_and_durability_warnings_are_independent() {
        for file in [true, false] {
            for parent in [true, false] {
                for verified in [true, false] {
                    let synced_parent = Cell::new(false);
                    let result = dispatch(
                        ok,
                        ok,
                        ok,
                        ok,
                        |_| {
                            if file {
                                Ok(())
                            } else {
                                Err(ErrorKind::Other.into())
                            }
                        },
                        || {
                            synced_parent.set(true);
                            if parent {
                                Ok(())
                            } else {
                                Err(ErrorKind::Other.into())
                            }
                        },
                        |_| {
                            if verified {
                                Ok(())
                            } else {
                                panic!("postcheck")
                            }
                        },
                    );
                    let CreateResult::Applied {
                        result,
                        location_unconfirmed,
                    } = result
                    else {
                        panic!("successful clone lost");
                    };
                    assert!(synced_parent.get());
                    assert_eq!(result, file && parent);
                    assert_eq!(location_unconfirmed.is_none(), verified);
                }
            }
        }
    }

    #[test]
    fn lost_destination_still_syncs_parent() {
        let synced = Cell::new(false);
        let result = dispatch(
            ok,
            ok,
            ok,
            || -> io::Result<()> { panic!("pin lost") },
            |_| ok(),
            || {
                synced.set(true);
                Ok(())
            },
            |_| ok(),
        );
        assert!(synced.get());
        assert!(matches!(
            result,
            CreateResult::Applied {
                result: false,
                location_unconfirmed: Some(_)
            }
        ));
    }
}
