//! Keep the object open for as long as its identifiers can be compared.
use std::{fs::File, io};

#[derive(Debug)]
pub(crate) struct Handle {
    #[cfg(unix)]
    file: same_file::Handle,
    #[cfg(windows)]
    file: File,
    #[cfg(windows)]
    key: (u32, u64),
    #[cfg(windows)]
    full: Option<pell_file_metadata::FileIdentity>,
}

#[cfg(test)]
thread_local! {
    static FAIL_QUERY_ON_DIRECTORY: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

impl Handle {
    #[cfg(test)]
    pub(crate) fn fail_next_query(directory: bool) {
        FAIL_QUERY_ON_DIRECTORY.set(Some(directory));
    }

    pub(crate) fn from_file(file: File) -> io::Result<Self> {
        Self::identify(file).map_err(opened_error)
    }

    fn identify(file: File) -> io::Result<Self> {
        #[cfg(test)]
        if let Some(directory) = FAIL_QUERY_ON_DIRECTORY.get()
            && file.metadata()?.is_dir() == directory
        {
            FAIL_QUERY_ON_DIRECTORY.set(None);
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(Self {
            #[cfg(unix)]
            file: same_file::Handle::from_file(file)?,
            #[cfg(windows)]
            key: pell_file_metadata::legacy_identity(&file)?,
            #[cfg(windows)]
            full: pell_file_metadata::optional_identity(&file)?,
            #[cfg(windows)]
            file,
        })
    }

    pub(crate) fn strict(file: File) -> io::Result<Self> {
        let handle = Self::from_file(file)?;
        #[cfg(windows)]
        if handle.full.is_none() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        Ok(handle)
    }

    pub(crate) fn as_file(&self) -> &File {
        #[cfg(unix)]
        return self.file.as_file();
        #[cfg(windows)]
        &self.file
    }

    pub(crate) fn same(&self, other: &Self) -> io::Result<bool> {
        #[cfg(unix)]
        return Ok(self.file == other.file);
        #[cfg(windows)]
        compare(self.key == other.key, self.full, other.full)
    }

    #[cfg(all(windows, test))]
    pub(crate) fn set_full(&mut self, source: Option<&Self>) {
        self.full = source.and_then(|handle| handle.full);
    }
}

/// A query on an open object cannot establish that its name is missing.
pub(crate) fn opened_error(error: io::Error) -> io::Error {
    if error.kind() == io::ErrorKind::NotFound {
        io::Error::other(error)
    } else {
        error
    }
}

#[cfg(any(windows, test))]
fn compare<T: Eq>(legacy_matches: bool, left: Option<T>, right: Option<T>) -> io::Result<bool> {
    match (left, right) {
        (Some(a), Some(b)) => Ok(legacy_matches && a == b),
        (None, None) => Ok(legacy_matches),
        _ => Err(io::ErrorKind::Unsupported.into()),
    }
}

#[cfg(test)]
#[test]
fn windows_identity_requires_consistent_evidence() -> io::Result<()> {
    let a = Some(7u128);
    let b = Some(7 | 1u128 << 64);
    assert!(!compare(true, a, b)?);
    for legacy in [true, false] {
        assert_eq!(compare(legacy, a, a)?, legacy);
        assert_eq!(compare::<u128>(legacy, None, None)?, legacy);
        assert!(compare(legacy, None, a).is_err());
        assert!(compare(legacy, a, None).is_err());
    }
    Ok(())
}
