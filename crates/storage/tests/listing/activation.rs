//! Activating one listed file, then reading that same file.

use super::*;
use pell_storage::inspection::{Failure, Page, Reader, Span};
use pell_storage::listing::ListedFile;
use std::io::Write;
use std::path::PathBuf;

const NOTE: &str = "outer/inner/note.md";
const TEXT: &str = "\u{feff}one\r\n";

/// `root/outer/inner/note.md` beside `elsewhere/inner/note.md`, below a
/// resolved path so that open handles can be found by path.
fn fixture() -> io::Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    for (parent, text) in [("root/outer/inner", TEXT), ("elsewhere/inner", "secret")] {
        fs::create_dir_all(base.join(parent))?;
        fs::write(base.join(parent).join("note.md"), text)?;
    }
    Ok((dir, base))
}

fn activate(root: &Path, relative: &str) -> io::Result<ListedFile> {
    Root::open(root)?.open_file(Path::new(relative))
}

#[test]
fn an_activated_file_is_read_with_its_exact_bytes() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let root = base.join("root");
    let listed = activate(&root, NOTE)?;
    let path = root.join("outer").join("inner").join("note.md");
    assert_eq!(listed.path(), path);
    assert_eq!(first_text(&listed), TEXT);
    Ok(())
}

#[test]
fn activations_match_by_file_and_not_by_name() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let root = base.join("root");
    let inner = root.join("outer").join("inner");
    let first = activate(&root, NOTE)?;
    assert!(first.same_file(&activate(&root, NOTE)?));

    fs::hard_link(inner.join("note.md"), inner.join("alias.md"))?;
    let alias = activate(&root, "outer/inner/alias.md")?;
    assert!(first.same_file(&alias));
    assert_eq!(first_text(&alias), TEXT);

    // Identical bytes do not make another file match.
    fs::write(inner.join("copy.md"), TEXT)?;
    assert!(!first.same_file(&activate(&root, "outer/inner/copy.md")?));
    Ok(())
}

#[test]
fn a_held_version_matches_the_renamed_file_even_after_both_names_change() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let root = base.join("root");
    let original = root.join(NOTE);
    let version = pell_storage::save::probe(&original)?;
    let moved = root.join("moved.md");
    fs::rename(&original, &moved)?;
    fs::write(&original, TEXT)?;

    let listed = activate(&root, "moved.md")?;
    let replacement = activate(&root, NOTE)?;
    fs::rename(&moved, root.join("again.md"))?;
    fs::write(&moved, TEXT)?;

    assert!(version.same_listed(&listed)?);
    assert!(!version.same_listed(&replacement)?);
    assert!(!version.same_listed(&activate(&root, "moved.md")?)?);
    Ok(())
}

#[test]
fn a_substitute_is_neither_matched_nor_read() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let root = base.join("root");
    let listed = activate(&root, NOTE)?;
    let moved = root.join("moved.md");
    fs::rename(listed.path(), &moved)?;
    fs::write(listed.path(), "substitute")?;

    assert!(!listed.same_file(&activate(&root, NOTE)?));
    assert!(listed.same_file(&activate(&root, "moved.md")?));
    // Inspection stays with the original through any number of retries.
    for _ in 0..2 {
        assert_eq!(first_text(&listed), TEXT);
    }
    Ok(())
}

#[test]
fn swapped_ancestors_and_roots_are_refused() -> io::Result<()> {
    for (swapped, target, kind) in [
        (
            "root/outer/inner",
            "elsewhere/inner",
            io::ErrorKind::NotADirectory,
        ),
        ("root/outer", "elsewhere", io::ErrorKind::NotADirectory),
        ("root", "elsewhere", io::ErrorKind::Other),
    ] {
        // Windows cannot make a junction from the resolved form of a path.
        let (dir, _) = fixture()?;
        let base = dir.path();
        let root = Root::open(&base.join("root"))?;
        fs::rename(base.join(swapped), base.join("moved"))?;
        link(&base.join(target), &base.join(swapped))?;
        assert_refused(root.open_file(Path::new(NOTE)), kind);
    }
    Ok(())
}

#[test]
fn a_leaf_that_is_a_link_or_folder_is_refused() -> io::Result<()> {
    let (dir, _) = fixture()?;
    let base = dir.path();
    let root = Root::open(&base.join("root"))?;
    let folder = root.open_file(Path::new("outer/inner"));
    assert_refused(folder, io::ErrorKind::Unsupported);

    let note = base.join("root").join(NOTE);
    fs::remove_file(&note)?;
    // On Windows this is a junction, which also cannot stand in for the file.
    link(&base.join("elsewhere"), &note)?;
    assert_refused(root.open_file(Path::new(NOTE)), io::ErrorKind::Unsupported);
    Ok(())
}

#[cfg(unix)]
#[test]
fn file_links_and_special_files_are_refused_without_waiting() -> io::Result<()> {
    use std::os::unix::{fs::symlink, net::UnixListener};
    use std::sync::mpsc;
    use std::time::Duration;

    // A socket path has to be short, so this does not use the nested fixture.
    let dir = tempfile::tempdir()?;
    File::create_new(dir.path().join("note.md"))?;
    symlink("note.md", dir.path().join("link"))?;
    symlink("missing", dir.path().join("dangling"))?;
    let _socket = UnixListener::bind(dir.path().join("socket"))?;
    let fifo = std::process::Command::new("mkfifo")
        .arg(dir.path().join("fifo"))
        .status()?;
    assert!(fifo.success());

    for name in ["link", "dangling", "socket", "fifo"] {
        let root = Root::open(dir.path())?;
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(root.open_file(Path::new(name)));
        });
        let result = receive
            .recv_timeout(Duration::from_secs(5))
            .expect("the refusal does not block");
        assert_refused(result, io::ErrorKind::Unsupported);
    }
    Ok(())
}

/// Creating a file link needs Developer Mode or an elevated account. Without
/// either, only the junction case above covers a linked leaf. The outcome goes
/// straight to stderr because the harness hides captured output on a pass.
#[cfg(windows)]
#[test]
fn file_links_are_refused_where_they_can_be_created() -> io::Result<()> {
    use std::os::windows::fs::symlink_file;
    const ERROR_PRIVILEGE_NOT_HELD: i32 = 1314;

    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("note.md"), TEXT)?;
    let root = Root::open(dir.path())?;
    for (target, name) in [("note.md", "link"), ("missing", "dangling")] {
        match symlink_file(target, dir.path().join(name)) {
            Err(error) if error.raw_os_error() == Some(ERROR_PRIVILEGE_NOT_HELD) => {
                writeln!(
                    io::stderr().lock(),
                    "windows file links: SKIPPED, not permitted"
                )?;
                return Ok(());
            }
            created => created?,
        }
        assert_refused(root.open_file(Path::new(name)), io::ErrorKind::Unsupported);
    }
    writeln!(
        io::stderr().lock(),
        "windows file links: EXERCISED, both refused"
    )?;
    Ok(())
}

#[test]
fn only_child_names_that_end_in_a_file_are_accepted() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let root = Root::open(&base.join("root"))?;
    for relative in [
        "",
        "/",
        "..",
        "outer/..",
        "../elsewhere/inner/note.md",
        "/note.md",
    ] {
        let result = root.open_file(Path::new(relative));
        assert_refused(result, io::ErrorKind::InvalidInput);
    }
    let missing = root.open_file(Path::new("outer/gone.md"));
    assert_refused(missing, io::ErrorKind::NotFound);
    Ok(())
}

// APFS refuses names that are not valid Unicode.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn a_name_that_is_not_unicode_can_be_activated() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    let name: OsString = std::os::unix::ffi::OsStringExt::from_vec(b"note-\xff".to_vec());
    #[cfg(windows)]
    let name: OsString = std::os::windows::ffi::OsStringExt::from_wide(&[0x6e, 0xd800]);

    let (_dir, base) = fixture()?;
    fs::write(base.join(&name), TEXT)?;
    let listed = Root::open(&base)?.open_file(Path::new(&name))?;
    assert_eq!(listed.path().file_name(), Some(name.as_os_str()));
    assert_eq!(first_text(&listed), TEXT);
    Ok(())
}

#[test]
fn readers_page_independently_and_keep_the_file_after_a_swap() -> io::Result<()> {
    let (_dir, base) = fixture()?;
    let path = base.join("root").join("large.bin");
    // Raw bytes keep every page to one window.
    let input: Vec<u8> = (0..20_000_u32).map(|index| (index % 251) as u8).collect();
    fs::write(&path, &input)?;
    let listed = activate(&base.join("root"), "large.bin")?;

    let mut readers = [open_reader(&listed), open_reader(&listed)];
    let mut seen = [Vec::new(), Vec::new()];
    for index in 0..3 {
        for (reader, seen) in readers.iter_mut().zip(&mut seen) {
            let page = reader.page(index).expect("page of the original");
            append(&page, seen);
            assert_eq!(page.next_offset().is_none(), index == 2);
        }
        if index == 0 {
            fs::rename(&path, base.join("moved"))?;
            fs::write(&path, vec![b'x'; input.len()])?;
        }
    }
    assert!(seen.iter().all(|seen| *seen == input));

    // An edit in place ends these readers. A retry reads the same file again.
    let mut writer = File::options().append(true).open(base.join("moved"))?;
    writer.write_all(b"more")?;
    assert!(matches!(readers[0].page(0), Err(Failure::Changed)));
    let mut last = Vec::new();
    append(
        &open_reader(&listed).page(2).expect("retried page"),
        &mut last,
    );
    assert!(last.ends_with(b"more"));
    Ok(())
}

#[test]
fn cloned_files_serve_different_pages_at_the_same_time() -> io::Result<()> {
    use std::sync::Barrier;
    const PAGES: usize = 3;
    const ROUNDS: usize = 300;

    let (_dir, base) = fixture()?;
    let input: Vec<u8> = (0..20_000_u32).map(|index| (index % 251) as u8).collect();
    fs::write(base.join("root").join("large.bin"), &input)?;
    let listed = activate(&base.join("root"), "large.bin")?;

    // Pages read alone, which together are the whole file.
    let mut alone = open_reader(&listed);
    let expected: Vec<Vec<u8>> = (0..PAGES)
        .map(|index| {
            let mut bytes = Vec::new();
            append(&alone.page(index as u64).expect("page"), &mut bytes);
            bytes
        })
        .collect();
    assert_eq!(expected.concat(), input);

    let barrier = Barrier::new(2);
    let run = |mut reader: Reader, first: usize| {
        let mut wrong = Vec::new();
        for round in 0..ROUNDS {
            let index = (first + round) % PAGES;
            barrier.wait();
            // Panicking here would leave the other thread waiting forever.
            let matches = reader.page(index as u64).is_ok_and(|page| {
                let mut bytes = Vec::new();
                append(&page, &mut bytes);
                bytes == expected[index]
            });
            if !matches {
                wrong.push((round, index));
            }
        }
        wrong
    };
    let left = open_reader(&listed.clone());
    let right = open_reader(&listed);
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| run(left, 0));
        let right = run(right, 1);
        (left.join().expect("reader thread"), right)
    });
    assert_eq!((left, right), (Vec::new(), Vec::new()));
    Ok(())
}

// macOS has no direct way to ask which files this process holds open.
#[cfg(any(target_os = "linux", windows))]
#[test]
fn dropping_the_last_holder_releases_the_file() -> io::Result<()> {
    use super::expansion::is_open;

    let (_dir, base) = fixture()?;
    let root = Root::open(&base.join("root"))?;
    let outer = base.join("root").join("outer");
    let inner = outer.join("inner");
    let note = inner.join("note.md");

    // Each pin keeps the immediate parent for checked binding. Neither
    // the pin nor a reader needs the intermediate traversal handles.
    let listed = root.open_file(Path::new(NOTE))?;
    assert!(is_open(&note)?);
    assert!(is_open(&inner)?);
    assert!(!is_open(&outer)?);
    let clone = listed.clone();
    drop(listed);
    assert!(is_open(&note)?);
    assert!(is_open(&inner)?);

    // A reader needs only the leaf. On Windows that alone can still
    // prevent moving its containing folder.
    let reader = open_reader(&clone);
    drop(clone);
    assert!(is_open(&note)?);
    assert!(!is_open(&inner)?);
    assert!(!is_open(&outer)?);
    drop(reader);
    assert!(!is_open(&note)?);
    assert!(!is_open(&inner)?);

    let refused = root.open_file(Path::new("outer/inner/gone.md"));
    assert_refused(refused, io::ErrorKind::NotFound);
    assert!(!is_open(&inner)?);
    assert!(!is_open(&outer)?);

    let renamed = outer.join("renamed");
    let moved = base.join("elsewhere/moved");
    fs::rename(&inner, &renamed)?;
    fs::rename(&renamed, &moved)?;
    assert_eq!(fs::read(moved.join("note.md"))?, TEXT.as_bytes());
    Ok(())
}

fn open_reader(listed: &ListedFile) -> Reader {
    listed.reader().expect("regular file")
}

fn first_page(listed: &ListedFile) -> Page {
    open_reader(listed).page(0).expect("first page")
}

fn first_text(listed: &ListedFile) -> String {
    let mut bytes = Vec::new();
    append(&first_page(listed), &mut bytes);
    String::from_utf8(bytes).expect("text fixture")
}

fn append(page: &Page, bytes: &mut Vec<u8>) {
    for (_, span) in page.spans() {
        bytes.extend_from_slice(match span {
            Span::Text(text) => text.as_bytes(),
            Span::Raw(raw) => raw,
        });
    }
}

fn assert_refused<T>(result: io::Result<T>, kind: io::ErrorKind) {
    let error = result.err().expect("the file is refused");
    assert_eq!(error.kind(), kind, "{error}");
}

#[cfg(unix)]
#[test]
fn listed_match_propagates_descriptor_exhaustion() -> io::Result<()> {
    // Limit only the child so other tests can continue opening files.
    const CHILD: &str = "PELL_LISTED_FD_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new("sh")
            .args(["-c", r#"ulimit -n 64 && exec "$1" --exact "$2""#, "sh"])
            .arg(std::env::current_exe()?)
            .arg(std::thread::current().name().expect("test name"))
            .env(CHILD, "1")
            .status()?;
        assert!(status.success());
        return Ok(());
    }
    let (_dir, base) = fixture()?;
    let root = base.join("root");
    let listed = activate(&root, NOTE)?;
    let version = pell_storage::save::probe(listed.path())?;
    let mut files = Vec::new();
    for _ in 0..64 {
        match File::open(listed.path()) {
            Ok(file) => files.push(file),
            Err(error) if error.raw_os_error() == Some(libc::EMFILE) => break,
            Err(error) => return Err(error),
        }
    }
    let result = version.same_listed(&listed);
    drop(files);
    assert_eq!(
        result.expect_err("cannot clone").raw_os_error(),
        Some(libc::EMFILE)
    );
    assert!(version.same_listed(&listed)?);
    Ok(())
}
