use super::*;
use crate::browse::{BrowseFiles, FolderBatch};
use std::{cell::Cell, fs, io, path::Path};

fn folder(path: &Path) -> ListedFolder {
    BrowseFiles::Native
        .open(path.canonicalize().expect("fixture"))
        .expect("pick")
        .folder()
}

fn plan(path: &Path, name: &str) -> CreationDecision<u64> {
    let request = CreationRequest::new_file(folder(path));
    let pin = request
        .pin(|| true)
        .expect("pin")
        .named(name, || true)
        .expect("name");
    CreationDecision::prepare(pin, 7, Origin::Client, Impact::default()).expect("prepare")
}

fn run(plan: CreationDecision<u64>) -> CreationReceipt {
    let id = plan.id();
    let right = plan.right();
    let allow = |scope: &u64, actual: Right| {
        assert_eq!((*scope, actual), (7, right));
        Ok(())
    };
    plan.commit(id, &7, Impact::default(), allow, allow, |_, _| true)
}

#[test]
fn authority_is_checked_before_and_after_inspection_and_again_at_dispatch() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    for allowed_checks in [0, 1] {
        let calls = Cell::new(0);
        let request = CreationRequest::new_folder(folder(dir.path()));
        let result = request.pin(|| {
            calls.set(calls.get() + 1);
            calls.get() <= allowed_checks
        });
        assert!(matches!(result, Err(Reason::Stale)));
        assert_eq!(calls.get(), allowed_checks + 1);
    }
    let pending = plan(dir.path(), "file");
    let id = pending.id();
    let count = Cell::new(0);
    let result = pending.commit(
        id,
        &7,
        Impact::default(),
        |_, right| {
            assert_eq!(right, Right::NewFile);
            count.set(1);
            Ok(())
        },
        |_, _| {
            assert_eq!(count.get(), 1);
            count.set(2);
            Err(Reason::Denied)
        },
        |_, _| panic!("no copy"),
    );
    assert_eq!(count.get(), 2);
    assert_eq!(result.outcome(), Outcome::Refused(Reason::Denied));
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn new_file_access_refusal_is_distinct_from_permission_denial() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let pending = plan(dir.path(), "note");
    let id = pending.id();
    let result = pending.commit(
        id,
        &7,
        Impact::default(),
        |_, right| {
            assert_eq!(right, Right::NewFile);
            Err(Reason::CopyAccess)
        },
        |_, _| panic!("refusal must precede dispatch"),
        |_, _| panic!("no copy"),
    );
    assert_eq!(result.outcome(), Outcome::Refused(Reason::CopyAccess));
    assert!(matches!(
        result.open_created(|| panic!("no pin")),
        Err(Reason::Unverified)
    ));
    assert_eq!(
        refusal(io::ErrorKind::PermissionDenied.into()),
        Reason::Denied
    );
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn wrong_plan_scope_or_impact_never_reaches_disk() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let other = plan(dir.path(), "other").id();
    for case in 0..3 {
        let pending = plan(dir.path(), "note");
        let id = if case == 0 { other } else { pending.id() };
        let impact = Impact {
            busy: case == 1,
            ..Impact::default()
        };
        let scope = if case == 2 { 8 } else { 7 };
        let receipt = pending.commit(
            id,
            &scope,
            impact,
            |_, _| panic!("stale"),
            |_, _| panic!("effect"),
            |_, _| panic!("no copy"),
        );
        assert_eq!(receipt.outcome(), Outcome::Refused(Reason::Stale));
    }
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn created_identity_requires_an_independent_open_and_keeps_occupied_bytes() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path();
    fs::write(path.join("taken"), b"keep")?;
    let occupied = run(plan(path, "taken"));
    assert_eq!(occupied.outcome(), Outcome::Refused(Reason::Exists));
    assert_eq!(fs::read(path.join("taken"))?, b"keep");
    let receipt = run(plan(path, "new"));
    assert_eq!(receipt.outcome(), Outcome::Applied);
    assert!(matches!(
        receipt.open_created(|| false),
        Err(Reason::Denied)
    ));
    assert!(fs::read(path.join("new"))?.is_empty());
    let receipt = run(plan(path, "own"));
    let pin = receipt.open_created(|| true).expect("open own pin");
    assert_eq!(pin.label(), path.canonicalize()?.join("own"));
    let request = CreationRequest::new_folder(folder(path));
    let pending = CreationDecision::prepare(
        request
            .pin(|| true)
            .expect("pin")
            .named("child", || true)
            .expect("name"),
        7,
        Origin::Native,
        Impact::default(),
    )
    .expect("prepare");
    assert_eq!(pending.right(), Right::NewFolder);
    let created = run(pending);
    assert_eq!(created.outcome(), Outcome::Applied);
    assert!(matches!(
        created.open_created(|| true),
        Err(Reason::Unverified)
    ));
    assert!(path.join("child").is_dir());
    Ok(())
}

#[test]
fn warnings_and_unknown_outcomes_never_synthesize_a_pin() {
    let postcheck = CreationReceipt::from_result(
        CreateResult::Applied {
            result: false,
            location_unconfirmed: Some(io::ErrorKind::NotFound.into()),
        },
        |synced| (None, Some(synced)),
    );
    assert_eq!(
        postcheck.outcome(),
        Outcome::AppliedWithWarning(Reason::CopyUnverified)
    );
    assert_eq!(postcheck.synced(), Some(false));
    let lost = CreationReceipt::from_result(
        CreateResult::OutcomeUnknown(io::ErrorKind::Interrupted.into()),
        |(): ()| panic!("unknown"),
    );
    assert_eq!(lost.outcome(), Outcome::OutcomeUnknown);
    for receipt in [lost, postcheck] {
        assert!(matches!(
            receipt.open_created(|| panic!("no pin")),
            Err(Reason::Unverified)
        ));
    }
}

#[test]
fn duplicate_is_a_separate_saved_bytes_right() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("note"), b"saved")?;
    let FolderBatch::Complete(entries) = folder(temp.path())
        .list()
        .expect("list")
        .next_batch(|| false)
    else {
        panic!("small fixture")
    };
    let entry = &entries[0];
    assert!(matches!(
        CreationRequest::duplicate(entry)
            .expect("file")
            .pin(|| true)
            .expect("pin")
            .named("note", || true),
        Err(Reason::Exists)
    ));
    assert!(matches!(
        CreationRequest::duplicate(entry)
            .expect("file")
            .pin(|| true)
            .expect("pin")
            .named("../copy", || true),
        Err(Reason::InvalidName)
    ));
    let request = CreationRequest::duplicate(entry).expect("copy");
    assert_eq!(request.right(), Right::DuplicateSaved);
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    assert!(matches!(
        request.pin(|| true).expect("pin").named("copy", || true),
        Err(Reason::Unsupported)
    ));
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    {
        let impact = Impact {
            dirty: true,
            open: true,
            ..Impact::default()
        };
        let pin = match request.pin(|| true).expect("pin").named("copy", || true) {
            Ok(pin) => pin,
            Err(Reason::Unsupported) => {
                #[cfg(any(target_os = "linux", windows))]
                assert!(
                    std::env::var_os("GITHUB_ACTIONS").is_none(),
                    "Duplicate must be supported in CI"
                );
                return Ok(());
            }
            Err(error) => panic!("pin: {error:?}"),
        };
        let pending = CreationDecision::prepare(pin, 7, Origin::Client, impact).expect("prepare");
        assert_eq!(pending.review(), Review::SavedBytes);
        let id = pending.id();
        let receipt = pending.commit(
            id,
            &7,
            impact,
            |_, _| panic!("missing approval"),
            |_, _| panic!("unapproved clone"),
            |_, _| panic!("no copy"),
        );
        assert_eq!(
            receipt.outcome(),
            Outcome::Refused(Reason::ApprovalRequired)
        );
    }
    assert!(!temp.path().join("copy").try_exists()?);
    Ok(())
}

#[cfg(target_os = "macos")]
mod apfs {
    use super::*;
    use std::{
        io::Write,
        os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        path::PathBuf,
        process::Command,
    };

    const SAVED: &[u8] = b"\xef\xbb\xbfsynthetic\r\n\x00\xff";
    const IMPACT: Impact = Impact {
        open: true,
        dirty: true,
        busy: false,
        incomplete: false,
        unresolved: false,
    };

    fn output(command: &mut Command) -> io::Result<String> {
        let result = command.env("LC_ALL", "C").output()?;
        if !result.status.success() {
            return Err(io::Error::other(
                String::from_utf8_lossy(&result.stderr).into_owned(),
            ));
        }
        String::from_utf8(result.stdout).map_err(io::Error::other)
    }

    fn acl(path: &Path) -> io::Result<String> {
        // Extended attributes can hide the ACL marker. Compare the entire
        // explicit -e listing after the header, independently of Storage.
        let result = Command::new("/bin/ls")
            .env("LC_ALL", "C")
            .arg("-lde")
            .arg(path)
            .output()?;
        if !result.status.success() || !result.stderr.is_empty() {
            return Err(io::Error::other("could not inspect fixture ACL"));
        }
        let listing = String::from_utf8(result.stdout).map_err(io::Error::other)?;
        let (header, entries) = listing.split_once('\n').expect("missing fixture listing");
        let name = path.to_str().expect("UTF-8 fixture path");
        assert!(
            header.strip_suffix(name).is_some_and(|prefix| {
                prefix.ends_with(' ') && prefix.split_whitespace().count() >= 8
            }),
            "unexpected fixture listing"
        );
        Ok(entries.to_owned())
    }

    fn private(path: &Path, uid: u32) -> io::Result<(u64, u64)> {
        let meta = path.symlink_metadata()?;
        assert!(meta.is_dir());
        assert_eq!(path.canonicalize()?, path);
        assert_eq!((meta.uid(), meta.mode() & 0o7777), (uid, 0o700));
        assert!(acl(path)?.is_empty());
        Ok((meta.dev(), meta.ino()))
    }

    struct Rule<'a>(&'a Path);
    impl Drop for Rule<'_> {
        fn drop(&mut self) {
            if let Err(error) = output(Command::new("/bin/chmod").arg("-N").arg(self.0)) {
                eprintln!("Fixture ACL cleanup failed {error}");
            }
        }
    }

    fn install<'a>(path: &'a Path, rule: &str) -> io::Result<Rule<'a>> {
        let expected = match rule {
            "everyone deny delete" => " 0: group:everyone deny delete\n",
            "everyone allow read,file_inherit,only_inherit" => {
                " 0: group:everyone allow list,file_inherit,only_inherit\n"
            }
            "everyone allow read,directory_inherit,only_inherit" => {
                " 0: group:everyone allow list,directory_inherit,only_inherit\n"
            }
            "everyone deny read,file_inherit,only_inherit" => {
                " 0: group:everyone deny list,file_inherit,only_inherit\n"
            }
            _ => panic!("unexpected fixture rule"),
        };
        let cleanup = Rule(path);
        output(Command::new("/bin/chmod").args(["+a", rule]).arg(path))?;
        assert_eq!(acl(path)?, expected);
        eprint!("Fixture ACL {expected}");
        Ok(cleanup)
    }

    fn witness(path: &Path, uid: u32, device: u64, expected: &str) -> io::Result<()> {
        let child = path.join("empty");
        let file = fs::File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&child)?;
        let meta = file.metadata()?;
        assert!(meta.is_file());
        assert_eq!(
            (meta.uid(), meta.dev(), meta.mode() & 0o7777),
            (uid, device, 0o600)
        );
        assert_eq!(meta.len(), 0);
        assert_eq!(acl(&child)?, expected);
        eprintln!("Empty 0600 witness ACL {expected:?}");
        Ok(())
    }

    fn approved(path: &Path) -> Result<CreationDecision<u64>, Reason> {
        let FolderBatch::Complete(entries) =
            folder(path).list().expect("list").next_batch(|| false)
        else {
            panic!("small listing")
        };
        assert_eq!(entries.len(), 1);
        let pin = CreationRequest::duplicate(&entries[0])
            .expect("file")
            .pin(|| true)
            .expect("selection")
            .named("copy", || true)?;
        let mut decision = CreationDecision::prepare(pin, 7, Origin::Native, IMPACT)?;
        assert_eq!(decision.review(), Review::SavedBytes);
        decision.approve(decision.id(), &7, IMPACT)?;
        Ok(decision)
    }

    fn commit(decision: CreationDecision<u64>, calls: &Cell<u32>) -> Outcome {
        let id = decision.id();
        decision
            .commit(
                id,
                &7,
                IMPACT,
                |_, _| Ok(()),
                |scope, right| {
                    calls.set(calls.get() + 1);
                    assert_eq!((*scope, right), (7, Right::DuplicateSaved));
                    Ok(())
                },
                |_, _| true,
            )
            .outcome()
    }

    fn verify(path: &Path, original: u64, copied: bool) -> io::Result<()> {
        let source = path.join("source");
        assert_eq!(source.symlink_metadata()?.ino(), original);
        assert_eq!(fs::read(&source)?, SAVED);
        assert!(acl(&source)?.is_empty());
        let target = path.join("copy");
        if copied {
            let metadata = target.symlink_metadata()?;
            assert!(metadata.is_file());
            assert_ne!(metadata.ino(), original);
            assert_eq!(fs::read(&target)?, SAVED);
            assert!(acl(&target)?.is_empty());
        } else {
            assert_eq!(
                target.symlink_metadata().expect_err("no copy").kind(),
                io::ErrorKind::NotFound
            );
        }
        assert_eq!(
            fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?.len(),
            if copied { 2 } else { 1 }
        );
        Ok(())
    }

    fn matrix(control: &str, blocked: &str) -> io::Result<()> {
        // The build owner supplies a private, local APFS scratch directory.
        let base =
            PathBuf::from(std::env::var_os("PELL_APFS_FIXTURE").expect("private fixture root"));
        let uid = output(Command::new("/usr/bin/id").arg("-u"))?
            .trim()
            .parse::<u32>()
            .expect("uid");
        assert_ne!(uid, 0);
        let (device, _) = private(&base, uid)?;
        let disk = output(Command::new("/bin/df").arg("-P").arg(&base))?;
        let volume = disk
            .lines()
            .nth(1)
            .and_then(|line| line.split_whitespace().next())
            .expect("volume");
        assert!(volume.starts_with("/dev/disk"));
        let mounts = output(&mut Command::new("/sbin/mount"))?;
        assert!(mounts.lines().any(|line| {
            line.starts_with(&format!("{volume} on "))
                && line.contains(" (apfs,")
                && line
                    .split(", ")
                    .any(|flag| flag.trim_end_matches(')') == "local")
        }));
        let outer = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&base)?;
        let root = outer.path().to_owned();
        let identity = private(&root, uid)?;
        assert_eq!(identity.0, device);
        let allowed = root.join("control");
        let denied = root.join("blocked");
        let control_probe = root.join("control-probe");
        let blocked_probe = root.join("blocked-probe");
        let directories = [&allowed, &denied, &control_probe, &blocked_probe];
        for path in directories {
            fs::DirBuilder::new().mode(0o700).create(path)?;
            assert_eq!(private(path, uid)?.0, device);
        }
        let make = |path: &Path| -> io::Result<u64> {
            let mut file = fs::File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(path.join("source"))?;
            let meta = file.metadata()?;
            assert_eq!((meta.uid(), meta.mode() & 0o7777), (uid, 0o600));
            assert!(acl(&path.join("source"))?.is_empty());
            file.write_all(SAVED)?;
            Ok(meta.ino())
        };
        let first = make(&allowed)?;
        let second = make(&denied)?;
        verify(&allowed, first, false)?;
        verify(&denied, second, false)?;
        // Real preparation also requires MNT_LOCAL and APFS on the held descriptors.
        let pending = approved(&denied).expect("approved before inheritance");
        let control_rule = install(&allowed, control)?;
        let blocked_rule = install(&denied, blocked)?;
        let control_probe_rule = install(&control_probe, control)?;
        let blocked_probe_rule = install(&blocked_probe, blocked)?;
        witness(&control_probe, uid, device, "")?;
        let inherited = match blocked {
            "everyone allow read,file_inherit,only_inherit" => {
                " 0: group:everyone inherited allow read\n"
            }
            "everyone deny read,file_inherit,only_inherit" => {
                " 0: group:everyone inherited deny read\n"
            }
            _ => panic!("unexpected witness rule"),
        };
        witness(&blocked_probe, uid, device, inherited)?;
        assert_eq!(private(&root, uid)?, identity);
        let calls = Cell::new(0);
        assert_eq!(
            commit(approved(&allowed).expect("noninheriting control"), &calls),
            Outcome::Applied
        );
        assert_eq!(calls.get(), 1);
        verify(&allowed, first, true)?;
        eprintln!("Control dispatched once, exact saved bytes and no ACL");
        calls.set(0);
        assert!(matches!(approved(&denied), Err(Reason::CopyAccess)));
        assert_eq!(calls.get(), 0);
        verify(&denied, second, false)?;
        eprintln!(
            "Fresh planning refused CopyAccess, zero dispatch, source intact, no copy or stage"
        );
        assert_eq!(
            commit(pending, &calls),
            Outcome::Refused(Reason::CopyAccess)
        );
        assert_eq!(calls.get(), 0);
        verify(&denied, second, false)?;
        eprintln!(
            "Final revalidation refused CopyAccess, zero dispatch, source intact, no copy or stage"
        );
        drop(blocked_probe_rule);
        drop(control_probe_rule);
        drop(blocked_rule);
        drop(control_rule);
        for path in directories {
            private(path, uid)?;
        }
        assert_eq!(private(&root, uid)?, identity);
        outer.close()?;
        assert!(!root.try_exists()?);
        eprintln!("Fixture ACLs cleared, private outer verified and fixture removed");
        Ok(())
    }

    #[test]
    #[ignore = "requires an isolated private APFS fixture and explicit ACL test clearance"]
    fn duplicate_checks_inherited_access_before_dispatch() -> io::Result<()> {
        matrix(
            "everyone deny delete",
            "everyone allow read,file_inherit,only_inherit",
        )
    }

    #[test]
    #[ignore = "requires separate clearance for the directory inheritance and deny matrix"]
    fn duplicate_distinguishes_directory_inheritance_and_file_deny() -> io::Result<()> {
        matrix(
            "everyone allow read,directory_inherit,only_inherit",
            "everyone deny read,file_inherit,only_inherit",
        )
    }

    #[test]
    #[ignore = "requires an isolated private APFS fixture and explicit new-file ACL test clearance"]
    fn new_file_checks_inherited_access_before_dispatch() -> io::Result<()> {
        const CONTROL: &str = "everyone deny delete";
        const BLOCKED: &str = "everyone allow read,file_inherit,only_inherit";

        let entries = |path: &Path, expected: &[&str]| -> io::Result<()> {
            let mut names = fs::read_dir(path)?
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<_>>>()?;
            names.sort_unstable();
            let mut expected = expected
                .iter()
                .copied()
                .map(OsString::from)
                .collect::<Vec<_>>();
            expected.sort_unstable();
            assert_eq!(names, expected, "contents of {}", path.display());
            Ok(())
        };
        let base =
            PathBuf::from(std::env::var_os("PELL_APFS_FIXTURE").expect("private fixture root"));
        let uid = output(Command::new("/usr/bin/id").arg("-u"))?
            .trim()
            .parse::<u32>()
            .expect("uid");
        assert_ne!(uid, 0);
        let base_identity = private(&base, uid)?;
        let device = base_identity.0;
        entries(&base, &[])?;
        let disk = output(Command::new("/bin/df").arg("-P").arg(&base))?;
        let volume = disk
            .lines()
            .nth(1)
            .and_then(|line| line.split_whitespace().next())
            .expect("volume");
        assert!(volume.starts_with("/dev/disk"));
        let mounts = output(&mut Command::new("/sbin/mount"))?;
        assert!(mounts.lines().any(|line| {
            line.starts_with(&format!("{volume} on "))
                && line.contains(" (apfs,")
                && line
                    .split(", ")
                    .any(|flag| flag.trim_end_matches(')') == "local")
        }));
        let outer = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(&base)?;
        let root = outer.path().to_owned();
        let identity = private(&root, uid)?;
        assert_eq!(identity.0, device);
        let control = root.join("control");
        let blocked = root.join("blocked");
        let control_probe = root.join("control-probe");
        let blocked_probe = root.join("blocked-probe");
        let directories = [&control, &blocked, &control_probe, &blocked_probe];
        for path in directories {
            fs::DirBuilder::new().mode(0o700).create(path)?;
            assert_eq!(private(path, uid)?.0, device);
            entries(path, &[])?;
        }
        let outer_entries = ["blocked", "blocked-probe", "control", "control-probe"];
        entries(&root, &outer_entries)?;

        let prepare = |request: CreationRequest, name: &str| {
            let pin = request.pin(|| true)?.named(name, || true)?;
            CreationDecision::prepare(pin, 7, Origin::Native, Impact::default())
        };
        let new_file =
            |path: &Path, name: &str| prepare(CreationRequest::new_file(folder(path)), name);
        let dispatch = |decision: CreationDecision<u64>, right, expected_authorizations| {
            let checks = Cell::new(0);
            let authorizations = Cell::new(0);
            let id = decision.id();
            let receipt = decision.commit(
                id,
                &7,
                Impact::default(),
                |scope, actual| {
                    assert_eq!((*scope, actual), (7, right));
                    checks.set(checks.get() + 1);
                    Ok(())
                },
                |scope, actual| {
                    assert_eq!((*scope, actual), (7, right));
                    assert_eq!(checks.get(), 1);
                    authorizations.set(authorizations.get() + 1);
                    Ok(())
                },
                |_, _| panic!("creation does not copy bytes"),
            );
            assert_eq!(checks.get(), 1);
            assert_eq!(authorizations.get(), expected_authorizations);
            receipt
        };

        // Drop the installed rules in reverse order before checking and removing the fixture,
        // including when a test assertion unwinds.
        let result = std::panic::catch_unwind(|| -> io::Result<()> {
            let _control_rule = install(&control, CONTROL)?;
            let _control_probe_rule = install(&control_probe, CONTROL)?;
            let _blocked_probe_rule = install(&blocked_probe, BLOCKED)?;
            witness(&control_probe, uid, device, "")?;
            entries(&control_probe, &["empty"])?;
            witness(
                &blocked_probe,
                uid,
                device,
                " 0: group:everyone inherited allow read\n",
            )?;
            entries(&blocked_probe, &["empty"])?;
            assert_eq!(private(&root, uid)?, identity);

            let pending = new_file(&blocked, "late").expect("prepare before inheritance");
            entries(&blocked, &[])?;
            let _blocked_rule = install(&blocked, BLOCKED)?;

            let receipt = dispatch(
                new_file(&control, "new").expect("noninheriting control"),
                Right::NewFile,
                1,
            );
            assert_eq!(receipt.outcome(), Outcome::Applied);
            let path = control.join("new");
            let meta = path.symlink_metadata()?;
            assert!(meta.is_file());
            assert_eq!(
                (
                    meta.uid(),
                    meta.dev(),
                    meta.mode() & 0o7777,
                    meta.nlink(),
                    meta.len()
                ),
                (uid, device, 0o600, 1, 0)
            );
            assert!(acl(&path)?.is_empty());
            let created = receipt.open_created(|| true).expect("open created file");
            let FolderBatch::Complete(listed) =
                folder(&control).list().expect("list").next_batch(|| false)
            else {
                panic!("small listing");
            };
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].name(), OsStr::new("new"));
            let opened = listed[0].file().expect("listed file").open().expect("open");
            assert!(created.same_file(&opened));
            entries(&control, &["new"])?;

            let taken = control.join("taken");
            let mut original = fs::File::options()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&taken)?;
            original.write_all(SAVED)?;
            let original_meta = original.metadata()?;
            entries(&control, &["new", "taken"])?;
            let receipt = run(new_file(&control, "taken").expect("prepare occupied name"));
            assert_eq!(receipt.outcome(), Outcome::Refused(Reason::Exists));
            let current = taken.symlink_metadata()?;
            assert!(current.is_file());
            assert_eq!(
                (current.dev(), current.ino()),
                (original_meta.dev(), original_meta.ino())
            );
            assert_eq!(fs::read(&taken)?, SAVED);
            entries(&control, &["new", "taken"])?;

            let request = CreationRequest::new_folder(folder(&control));
            let receipt = dispatch(
                prepare(request, "child").expect("prepare new folder"),
                Right::NewFolder,
                1,
            );
            assert_eq!(receipt.outcome(), Outcome::Applied);
            let child = control.join("child");
            assert!(child.symlink_metadata()?.is_dir());
            entries(&child, &[])?;
            entries(&control, &["child", "new", "taken"])?;

            assert!(matches!(
                new_file(&blocked, "fresh"),
                Err(Reason::CopyAccess)
            ));
            entries(&blocked, &[])?;
            let receipt = dispatch(pending, Right::NewFile, 0);
            assert_eq!(receipt.outcome(), Outcome::Refused(Reason::CopyAccess));
            entries(&blocked, &[])?;
            entries(&root, &outer_entries)?;
            Ok(())
        });
        for path in directories {
            assert_eq!(private(path, uid)?.0, device);
        }
        assert_eq!(private(&root, uid)?, identity);
        outer.close()?;
        assert!(!root.try_exists()?);
        assert_eq!(private(&base, uid)?, base_identity);
        entries(&base, &[])?;
        match result {
            Ok(result) => result,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
}

#[test]
fn duplicate_residue_survives_denial_uncertainty_and_applied_warnings() {
    use pell_storage::listing::duplicate::stage_cleanup_failure;

    let receipt = |result: CreateResult<bool>| {
        CreationReceipt::from_result(result, |synced| (None, Some(synced)))
    };
    let refused = receipt(CreateResult::Refused(stage_cleanup_failure()));
    assert_eq!(refused.outcome(), Outcome::Refused(Reason::Unverified));
    let denied = refused.with_denial(Some(Reason::Denied));
    assert_eq!(denied.outcome(), Outcome::Refused(Reason::Denied));
    assert_eq!(denied.synced(), None);

    let unknown = receipt(CreateResult::OutcomeUnknown(stage_cleanup_failure()));
    assert_eq!(unknown.outcome(), Outcome::OutcomeUnknown);
    assert_eq!(unknown.synced(), None);

    let applied = receipt(CreateResult::Applied {
        result: false,
        location_unconfirmed: Some(stage_cleanup_failure()),
    });
    assert_eq!(
        applied.outcome(),
        Outcome::AppliedWithWarning(Reason::CopyUnverified)
    );
    assert_eq!(applied.synced(), Some(false));
    for result in [denied, unknown, applied] {
        assert_eq!(result.stage_residue(), StageResidue::MayRemain);
        assert!(result.created.is_none());
    }
}

#[test]
fn unmarked_duplicate_errors_leave_residue_unreported() {
    let lookalike = pell_storage::listing::duplicate::stage_cleanup_failure().to_string();
    for result in [
        CreateResult::Refused(io::Error::other(lookalike)),
        CreateResult::OutcomeUnknown(io::ErrorKind::Interrupted.into()),
        CreateResult::Applied {
            result: false,
            location_unconfirmed: Some(io::Error::other("source changed")),
        },
        CreateResult::Applied {
            result: false,
            location_unconfirmed: None,
        },
    ] {
        let receipt = CreationReceipt::from_result(result, |synced| (None, Some(synced)));
        assert_eq!(receipt.stage_residue(), StageResidue::Unreported);
    }
}

#[test]
fn duplicate_stop_requires_an_observed_false_return() {
    for (calls, expected) in [
        (vec![], DuplicateStop::NotObserved),
        (vec![true, true], DuplicateStop::NotObserved),
        (vec![true, false], DuplicateStop::Requested),
    ] {
        let mut seen = Vec::new();
        let mut stop = DuplicateStop::NotObserved;
        {
            let mut progress = stop.observe(|offset, total| {
                seen.push((offset, total));
                calls[seen.len() - 1]
            });
            for (offset, &answer) in calls.iter().enumerate() {
                assert_eq!(progress(offset as u64, 17), answer);
            }
        }
        let receipt = CreationReceipt::duplicate(
            CreateResult::Refused(io::ErrorKind::Interrupted.into()),
            stop,
        );
        assert_eq!(
            seen,
            (0..calls.len() as u64)
                .map(|offset| (offset, 17))
                .collect::<Vec<_>>()
        );
        assert_eq!(receipt.duplicate_stop(), expected);
        assert_eq!(receipt.outcome(), Outcome::Refused(Reason::Unverified));
    }
}

#[test]
fn stop_request_does_not_explain_or_replace_the_duplicate_result() {
    use pell_storage::listing::duplicate::stage_cleanup_failure;

    let stopped = |result| {
        let mut stop = DuplicateStop::NotObserved;
        assert!(!stop.observe(|_, _| false)(5, 10));
        CreationReceipt::duplicate(result, stop)
    };
    let failed = stopped(CreateResult::Refused(
        io::ErrorKind::PermissionDenied.into(),
    ));
    assert_eq!(failed.outcome(), Outcome::Refused(Reason::Denied));
    assert_eq!(failed.duplicate_stop(), DuplicateStop::Requested);
    assert_eq!(failed.stage_residue(), StageResidue::Unreported);

    let denied =
        stopped(CreateResult::Refused(stage_cleanup_failure())).with_denial(Some(Reason::Stale));
    assert_eq!(denied.outcome(), Outcome::Refused(Reason::Stale));
    assert_eq!(denied.synced(), None);
    let unknown = stopped(CreateResult::OutcomeUnknown(stage_cleanup_failure()));
    assert_eq!(unknown.outcome(), Outcome::OutcomeUnknown);
    assert_eq!(unknown.synced(), None);
    let applied = stopped(CreateResult::Applied {
        result: false,
        location_unconfirmed: Some(stage_cleanup_failure()),
    });
    assert_eq!(
        applied.outcome(),
        Outcome::AppliedWithWarning(Reason::CopyUnverified)
    );
    assert_eq!(applied.synced(), Some(false));
    for receipt in [denied, unknown, applied] {
        assert_eq!(receipt.duplicate_stop(), DuplicateStop::Requested);
        assert_eq!(receipt.stage_residue(), StageResidue::MayRemain);
        assert!(receipt.created.is_none());
    }
}

#[test]
fn preflight_and_ordinary_creation_have_no_duplicate_stop_request() {
    let preflight = CreationReceipt::refused(Reason::Stale);
    let ordinary = CreationReceipt::from_result(
        CreateResult::Applied {
            result: (),
            location_unconfirmed: None,
        },
        |()| (None, None),
    );
    for receipt in [preflight, ordinary] {
        assert_eq!(receipt.duplicate_stop(), DuplicateStop::NotObserved);
    }
}
