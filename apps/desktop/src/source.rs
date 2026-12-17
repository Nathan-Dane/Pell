use pell_storage::inspection::{Failure, Reader, Span};
use pell_views::presentation::{Inspection, ReadError, SourcePage, SourceSpan};
use std::path::PathBuf;

pub fn inspect(path: PathBuf) -> Inspection {
    let mut reader = None;
    Inspection::new(move |index| {
        if reader.is_none() {
            reader = Some(Reader::open(&path).map_err(classify)?);
        }
        let page = reader
            .as_mut()
            .expect("opened")
            .page(index)
            .map_err(classify)?;
        let mut spans = Vec::new();
        let mut offset = 0;
        for (start, span) in page.spans() {
            if spans.is_empty() {
                offset = start;
            }
            match (span, spans.last_mut()) {
                (Span::Text(text), _) => spans.push(SourceSpan::Text(text.into())),
                (Span::Raw(bytes), Some(SourceSpan::Raw(run))) => run.extend_from_slice(bytes),
                (Span::Raw(bytes), _) => spans.push(SourceSpan::Raw(bytes.into())),
            }
        }
        Ok(SourcePage {
            offset,
            spans,
            more: page.next_offset().is_some(),
        })
    })
}

fn classify(error: Failure) -> ReadError {
    match error {
        Failure::Unsupported => ReadError::Unsupported,
        Failure::Changed => ReadError::Changed,
        Failure::Io(_) => ReadError::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{self, Write},
    };

    fn load(session: &mut Inspection) {
        let response = session.take_read().expect("request").execute();
        assert!(session.deliver(response));
    }

    #[test]
    fn path_inspection_separates_bytes_and_navigates_split_text() -> io::Result<()> {
        let name = format!("pell source 🌱 {}", std::process::id());
        #[cfg(target_os = "linux")]
        let name = {
            use std::os::unix::ffi::OsStrExt;
            let mut name = std::ffi::OsString::from(name);
            name.push(std::ffi::OsStr::from_bytes(b"\xff"));
            name
        };
        let path = std::env::temp_dir().join(name);
        let mut writer = fs::File::create_new(&path)?;
        writer.write_all(&[b'a'; 4095])?;
        writer.write_all("🌱\\xFF".as_bytes())?;
        writer.write_all(b"\xff\0")?;
        drop(writer);
        let mut session = inspect(path.clone());
        load(&mut session);
        let first = [SourceSpan::Text("a".repeat(4095))];
        assert_eq!(session.present().spans, first);
        session.activate(session.present().navigation[1].activation.expect("next"));
        load(&mut session);
        assert_eq!(
            session.present().spans,
            [
                SourceSpan::Text("🌱\\xFF".into()),
                SourceSpan::Raw(vec![255, 0])
            ]
        );
        session.activate(
            session.present().navigation[0]
                .activation
                .expect("previous"),
        );
        load(&mut session);
        assert_eq!(session.present().spans, first);
        drop(session);
        fs::remove_file(path)
    }

    #[test]
    fn missing_path_is_a_read_failure() {
        let mut session = inspect(PathBuf::new());
        load(&mut session);
        assert_eq!(session.present().status, "Could not read the file.");
        assert!(
            session
                .present()
                .navigation
                .iter()
                .all(|item| item.activation.is_none())
        );
    }
}
