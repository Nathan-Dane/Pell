//! Compare a held version with its path. This reads only. It asks for no write
//! access and never takes the save lock, so a stalled disk cannot hold up a save.
use super::*;

/// What one read showed about a held version. No answer grants a write or
/// replaces the version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The same file has the same bytes, access and supported metadata.
    Same,
    /// Another item took the place of the file or its folder, or the bytes differ.
    Changed,
    Missing,
    /// The read proved none of these. Lost access, changed permissions or
    /// metadata and a file still being written all end here.
    Unknown,
}

/// Read at most the held length and one more byte. Run on a worker.
pub fn recheck(path: &Path, expected: &Version) -> Standing {
    if path != expected.path.as_path() {
        return Standing::Unknown;
    }
    expected.observe().unwrap_or(Standing::Unknown)
}

impl Version {
    fn observe(&self) -> io::Result<Standing> {
        let file = match self.locate()? {
            Ok(file) => file,
            Err(standing) => return Ok(standing),
        };
        let before = stamp(&file.as_file().metadata()?)?;
        // The extra byte shows a longer file without reading the rest of it.
        let limit = self.text.len() + 1;
        let mut bytes = Vec::with_capacity(limit);
        file.as_file().take(limit as u64).read_to_end(&mut bytes)?;
        let current = match self.locate()? {
            Ok(file) => file,
            Err(standing) => return Ok(standing),
        };
        if stamp(&current.as_file().metadata()?)? != before {
            return Ok(Standing::Unknown);
        }
        Ok(if bytes != self.text.as_bytes() {
            Standing::Changed
        } else if self.keeps_metadata(current.as_file())? {
            Standing::Same
        } else {
            Standing::Unknown
        })
    }

    /// Open the held file at its own path, or say what is there instead.
    fn locate(&self) -> io::Result<Result<Handle, Standing>> {
        match self.open_in_place() {
            Ok(file) => Ok(file.ok_or(Standing::Changed)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Err(Standing::Missing)),
            Err(error) => Err(error),
        }
    }

    /// None means that another item is in place of the file or its folder.
    fn open_in_place(&self) -> io::Result<Option<Handle>> {
        let parent = match directory(parent_path(&self.path)?) {
            // Our own refusal, so a link or a file now stands for a folder. The
            // system can use the same kind for a failure that proves nothing.
            Err(error) if refused_kind(&error) => {
                return Ok(None);
            }
            other => other?,
        };
        let metadata = fs::symlink_metadata(&self.path)?;
        if !parent.same(&self.parent)? || !metadata.is_file() || is_link(&metadata) {
            return Ok(None);
        }
        let file = Handle::from_file(no_follow_options().open(&self.path)?)?;
        Ok(file.same(&self.file)?.then_some(file))
    }

    fn keeps_metadata(&self, file: &File) -> io::Result<bool> {
        let metadata = check_document(file)?;
        #[cfg(windows)]
        {
            let current = pell_file_metadata::document_metadata(file)?;
            if current.security != self.security.as_ref()
                || current.zone.as_deref() != self.zone.as_deref()
            {
                return Ok(false);
            }
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if extended_attributes(file)? != *self.attributes {
            return Ok(false);
        }
        Ok(access(&metadata) == self.access)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> io::Result<(tempfile::TempDir, PathBuf)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        Ok((dir, root))
    }

    #[test]
    fn a_recheck_compares_the_held_file_and_its_exact_bytes() -> io::Result<()> {
        let (_dir, root) = folder()?;
        let path = root.join("note");
        let moved = root.join("moved");
        let original = "\u{feff}one\r\n";
        fs::write(&path, original)?;
        let version = probe(&path)?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        for bytes in [
            &b"\xef\xbb\xbftwo\r\n"[..],
            b"\xef\xbb\xbfone\r\n\n",
            b"\xef\xbb\xbfone\n",
            b"one\r\n",
            b"\xff",
            b"",
        ] {
            fs::write(&path, bytes)?;
            assert_eq!(recheck(&path, &version), Standing::Changed);
            assert_eq!(fs::read(&path)?, bytes);
        }
        fs::write(&path, original)?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        fs::rename(&path, &moved)?;
        assert_eq!(recheck(&path, &version), Standing::Missing);
        // Identical bytes in another file are still another file.
        fs::write(&path, original)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        fs::remove_dir(&path)?;
        fs::rename(&moved, &path)?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        // The version speaks for its own path only.
        assert_eq!(recheck(&moved, &version), Standing::Unknown);
        assert_eq!(fs::read(&path)?, original.as_bytes());
        assert_eq!(root.read_dir()?.count(), 1);
        Ok(())
    }

    #[test]
    fn a_recheck_covers_the_largest_note_and_notices_one_byte_more() -> io::Result<()> {
        let (_dir, root) = folder()?;
        let path = root.join("note");
        let mut bytes = vec![b'a'; EDITABLE_LIMIT];
        fs::write(&path, &bytes)?;
        let version = probe(&path)?;
        assert_eq!(recheck(&path, &version), Standing::Same);
        bytes[EDITABLE_LIMIT - 1] = b'b';
        fs::write(&path, &bytes)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        bytes[EDITABLE_LIMIT - 1] = b'a';
        bytes.push(b'a');
        fs::write(&path, &bytes)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        Ok(())
    }

    #[test]
    fn a_recheck_does_not_wait_for_a_save() -> io::Result<()> {
        let (_dir, root) = folder()?;
        let path = root.join("note");
        fs::write(&path, "original")?;
        let version = probe(&path)?;
        let _save = serialize()?;
        assert_eq!(recheck(&path, &version), Standing::Same);
        Ok(())
    }

    #[test]
    fn metadata_alone_proves_no_change() -> io::Result<()> {
        let (_dir, root) = folder()?;
        let path = root.join("note");
        fs::write(&path, "original")?;
        let version = probe(&path)?;
        let link = root.join("second");
        fs::hard_link(&path, &link)?;
        assert_eq!(recheck(&path, &version), Standing::Unknown);
        fs::remove_file(link)?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        let permissions = fs::metadata(&path)?.permissions();
        let mut read_only = permissions.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&path, read_only.clone())?;
        assert_eq!(recheck(&path, &version), Standing::Unknown);
        fs::set_permissions(&path, permissions.clone())?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        // Different bytes stay proof, even when the file is read-only too.
        fs::write(&path, "outside")?;
        fs::set_permissions(&path, read_only)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        fs::set_permissions(&path, permissions)?;
        assert_eq!(fs::read(&path)?, b"outside");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_folder_or_a_link_is_a_change_and_lost_access_is_not() -> io::Result<()> {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let (_dir, root) = folder()?;
        let folder = root.join("folder");
        let away = root.join("away");
        fs::create_dir(&folder)?;
        let path = folder.join("note");
        fs::write(&path, "original")?;
        let version = probe(&path)?;

        fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
        assert_eq!(recheck(&path, &version), Standing::Unknown);
        fs::set_permissions(&path, fs::Permissions::from_mode(version.access.0 & 0o777))?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        fs::rename(&folder, &away)?;
        assert_eq!(recheck(&path, &version), Standing::Missing);
        symlink(&away, &folder)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        fs::remove_file(&folder)?;
        fs::create_dir(&folder)?;
        assert_eq!(recheck(&path, &version), Standing::Missing);
        // Even the held file does not vouch for a different folder.
        fs::rename(away.join("note"), &path)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        fs::rename(&path, away.join("note"))?;
        fs::remove_dir(&folder)?;
        fs::rename(&away, &folder)?;
        assert_eq!(recheck(&path, &version), Standing::Same);

        let moved = folder.join("moved");
        fs::rename(&path, &moved)?;
        symlink(&moved, &path)?;
        assert_eq!(recheck(&path, &version), Standing::Changed);
        assert_eq!(fs::read(moved)?, b"original");
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_changed_attribute_is_inconclusive() -> io::Result<()> {
        use rustix::fs::{XattrFlags, fsetxattr};

        let (_dir, root) = folder()?;
        let path = root.join("note");
        fs::write(&path, "original")?;
        let version = probe(&path)?;
        let file = open_regular(&path, true)?;
        fsetxattr(&file, "org.pell.synthetic", b"tag", XattrFlags::empty())?;
        assert_eq!(recheck(&path, &version), Standing::Unknown);
        Ok(())
    }
}
