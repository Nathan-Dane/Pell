//! Publish a complete, reopenable UTF-8 note without replacing any destination.
use crate::inspection::{EDITABLE_LIMIT, is_raw_control};
use std::io::{self, Write};
use std::path::Path;

/// Run on a worker thread with the exact path returned by Save As.
/// The temporary file lives on the destination volume. Sync its contents
/// before publishing. This does not promise directory durability on power loss.
pub fn save_new(path: &Path, text: &str) -> io::Result<()> {
    if text.len() > EDITABLE_LIMIT || text.contains(is_raw_control) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    publish(path, |out| out.write_all(text.as_bytes()))
}

fn publish(
    path: &Path,
    write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|_| path.is_absolute() && path.file_name().is_some())
        .ok_or(io::ErrorKind::InvalidInput)?;
    #[cfg(windows)]
    if path
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().contains(&b':'))
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    write(stage.as_file_mut())?;
    stage.as_file().sync_all()?;
    stage.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspection::Reader;
    use std::fs;

    #[test]
    fn exact_reopen_including_the_edit_limit() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let limit = "x".repeat(EDITABLE_LIMIT);
        for (i, text) in [
            "",
            "\u{feff}",
            "\u{feff}\u{feff}a\r\n日\re\u{301}\n🌱",
            &limit,
        ]
        .iter()
        .enumerate()
        {
            let path = dir.path().join(i.to_string());
            save_new(&path, text)?;
            let page = Reader::open(&path)
                .expect("valid test fixture")
                .page(0)
                .expect("valid test fixture");
            let (prefix, body) = page.editable_copy().expect("valid test fixture");
            assert_eq!([prefix, body.as_bytes()].concat(), text.as_bytes());
        }
        Ok(())
    }

    #[test]
    fn failures_leave_no_partial_file_and_never_clobber_a_racing_writer() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("draft.txt");
        assert!(save_new(&path, &"x".repeat(EDITABLE_LIMIT + 1)).is_err());
        assert!(save_new(&path, "x\0").is_err());
        assert!(
            publish(&path, |out| {
                out.write_all(b"partial")?;
                Err(io::Error::other("write failed"))
            })
            .is_err()
        );
        assert_eq!(dir.path().read_dir()?.count(), 0);
        let race = publish(&path, |out| {
            out.write_all(b"ours")?;
            fs::File::create_new(&path)?.write_all(b"theirs")
        });
        assert!(race.is_err());
        assert!(save_new(&path, "retry").is_err());
        assert_eq!(fs::read(path)?, b"theirs");
        assert_eq!(dir.path().read_dir()?.count(), 1);
        Ok(())
    }
}
