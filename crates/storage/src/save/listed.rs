//! Worker-side identity checks for opening a listed file.
use super::{
    EDITABLE_LIMIT, Expectation, Handle, SaveText, Version, access, capture, directory, identity,
    parent_path, refused_kind,
};
use crate::listing::ListedFile;
use std::{
    io::{self, ErrorKind},
    path::Path,
    sync::Arc,
};

impl Version {
    /// Compare two captured objects without reopening either name.
    pub fn same_held(&self, other: &Self) -> io::Result<bool> {
        self.file.same(&other.file)
    }

    /// The caller reached this parent again from the checked root. Both the
    /// parent and the leaf must still be the ones held since activation.
    pub(crate) fn from_listed(
        path: &Path,
        reached: Handle,
        pinned_parent: &Handle,
        pinned_file: &Handle,
    ) -> io::Result<Self> {
        if !reached.same(pinned_parent)? {
            return Err(ErrorKind::AlreadyExists.into());
        }
        let captured = capture(
            path,
            parent_path(path)?,
            &reached,
            Some(Expectation::Identity {
                file: pinned_file,
                editable: true,
            }),
            EDITABLE_LIMIT,
        )?;
        let text = String::from_utf8(captured.bytes).map_err(|_| ErrorKind::InvalidData)?;
        SaveText::Flat(&text).validate()?;
        Ok(Self {
            path: path.into(),
            text: text.into(),
            parent: Arc::new(reached),
            #[cfg(windows)]
            security: pell_file_metadata::metadata(captured.file.as_file())?.into(),
            #[cfg(target_os = "macos")]
            attributes: Arc::new(captured.attributes),
            file: Arc::new(captured.file),
            access: access(&captured.metadata),
        })
    }
}

impl ListedFile {
    /// Does an editable tab's own name reach this pin without following
    /// links? This is activation evidence only. Never resolve the pin's label.
    pub fn same_entry(&self, bound: &Path) -> io::Result<bool> {
        let dir = parent_path(bound)?;
        let parent = match directory(dir) {
            Err(error) if error.kind() == ErrorKind::NotFound || refused_kind(&error) => {
                return Ok(false);
            }
            result => result?,
        };
        let file = match identity(bound) {
            Err(error) if refused_kind(&error) => return Ok(false),
            result => result?,
        };
        let Some(file) = file else { return Ok(false) };
        super::check_parent(dir, &parent)?;
        self.matches_handle(&file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::Root;
    use std::fs;

    #[test]
    fn binding_checks_both_held_objects_even_for_identical_text() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("note");
        let text = "\u{feff}港\r\n";
        fs::write(&path, text)?;
        let original = super::super::probe(&path)?;
        let bind = |parent: &Handle| {
            Version::from_listed(&path, directory(&root)?, parent, &original.file)
        };
        let bound = bind(&original.parent)?;
        assert_eq!(bound.text(), text);
        assert!(bound.same_held(&original)?);
        let other = root.join("other");
        fs::create_dir(&other)?;
        assert_eq!(
            bind(&directory(&other)?).expect_err("wrong parent").kind(),
            ErrorKind::AlreadyExists
        );
        fs::rename(&path, root.join("old"))?;
        fs::write(&path, text)?;
        assert_eq!(
            bind(&original.parent).expect_err("replaced leaf").kind(),
            ErrorKind::AlreadyExists
        );
        assert!(!original.same_held(&super::super::probe(&path)?)?);
        Ok(())
    }

    #[test]
    fn entry_uses_only_the_tab_name_and_does_not_follow_links() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let path = root.join("note");
        fs::write(&path, "text")?;
        let pin = Root::open(&root)?.open_file(Path::new("note"))?;
        let moved = root.join("moved");
        fs::rename(&path, &moved)?;
        assert!(pin.same_entry(&moved)?);
        assert!(!pin.same_entry(&path)?);
        fs::write(&path, "text")?;
        assert!(!pin.same_entry(&path)?);
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&moved, root.join("link"))?;
            symlink(&root, root.join("alias"))?;
            assert!(!pin.same_entry(&root.join("link"))?);
            assert!(!pin.same_entry(&root.join("alias/moved"))?);
        }
        Ok(())
    }
}
