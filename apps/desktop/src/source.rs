use pell_storage::inspection::{Failure, Reader, Span};
use pell_storage::save;
use pell_views::presentation::files::{CheckedFiles, DiskVersion, Files};
use pell_views::presentation::{Inspection, ReadError, SourcePage, SourceSpan};
use std::path::PathBuf;

fn version(snapshot: save::Version) -> DiskVersion {
    DiskVersion::from_shared_text(snapshot.shared_text(), snapshot)
}

pub fn files() -> Files {
    Files {
        inspect,
        save_new: save::save_new,
        checked: Some(CheckedFiles {
            same_destination: save::same_destination,
            same_object: |version, path| {
                version
                    .token::<save::Version>()
                    .ok_or(std::io::ErrorKind::InvalidData)?
                    .same_object(path)
            },
            probe: |path| save::probe(path).map(version),
            create: |path, (prefix, content)| {
                save::create_snapshot(path, prefix, content).map(version)
            },
            replace: |path, expected, (prefix, content)| {
                let snapshot = expected
                    .token::<save::Version>()
                    .ok_or(std::io::ErrorKind::InvalidInput)?;
                save::replace_snapshot(path, snapshot, prefix, content).map(version)
            },
        }),
    }
}

pub fn inspect(path: PathBuf) -> Inspection {
    let hint = pell_format_core::extension_hint(
        path.extension(),
        &[
            pell_format_csv::DEFAULT.format,
            pell_format_tsv::DEFAULT.format,
        ],
    );
    let source_path = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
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
            editable: page.editable_copy(),
            offset,
            spans,
            more: page.next_offset().is_some(),
        })
    })
    .with_path(source_path)
    .with_extension_hint(hint.map(|format| format.id))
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
    use pell_storage::inspection::EDITABLE_LIMIT;
    use std::{
        fs,
        io::{self, Write},
    };

    #[test]
    fn picker_round_trip_and_failed_replacement() -> io::Result<()> {
        use pell_views::presentation::files::Opened;
        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-new-{}", std::process::id()));
        assert!(files.open(path.clone()).is_none());
        let ordinary = format!("\u{feff}{}", "Row 🌱\r\n".repeat(10 * 1024));
        assert_eq!(ordinary.len(), 100 * 1024 + "\u{feff}".len());
        let limit = "🌱".repeat(EDITABLE_LIMIT / "🌱".len());
        for text in ["", "\u{feff}日本\r\næ\rc\nz", &ordinary, &limit] {
            (files.save_new)(&path, text)?;
            let Some(Opened::Editable(mut editor)) = files.open(path.clone()) else {
                panic!("expected editable file")
            };
            assert_eq!(editor.destination(), Some(path.as_path()));
            assert!(editor.request_close().is_none());
            assert_eq!(editor.draft().expect("reopened").text(), text);
            assert!((files.save_new)(&path, "other").is_err());
            assert_eq!(fs::read(&path)?, text.as_bytes());
            fs::remove_file(&path)?;
        }
        for (bytes, paged) in [(vec![0xff], false), (vec![b'a'; EDITABLE_LIMIT + 1], true)] {
            fs::File::create_new(&path)?.write_all(&bytes)?;
            let Some(Opened::ReadOnly(reader)) = files.open(path.clone()) else {
                panic!("expected read-only file")
            };
            assert_eq!(reader.present().navigation[1].activation.is_some(), paged);
            drop(reader);
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    #[test]
    fn checked_save_records_only_the_written_revision_and_refuses_external_edits() -> io::Result<()>
    {
        use pell_views::operations::{FileCompletion, FileLifecycle, FileSource};
        use pell_views::presentation::SourceCommand;
        use pell_views::presentation::files::Opened;

        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-update-{}", std::process::id()));
        let original = "\u{feff}港\r\n🌱\re\u{301}\n";
        fs::File::create_new(&path)?.write_all(original.as_bytes())?;
        {
            let disk = (files.checked.expect("checked adapter").probe)(&path)?;
            let stored = disk.token::<save::Version>().expect("storage token");
            assert_eq!(disk.text(), original);
            assert!(std::ptr::eq(disk.text(), stored.text()));
        }
        let Some(Opened::Editable(mut editor)) = files.open(path.clone()) else {
            panic!("expected editable file")
        };
        let mut lifecycle = FileLifecycle::default();
        let input = editor.source_input().expect("loaded");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("edit");
        lifecycle.open_menu();
        let save = lifecycle
            .start_save(FileSource::Document(&editor))
            .expect("save");
        let input = editor.source_input().expect("saving");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("later edit");
        let delivery = save.execute(files);
        assert!(matches!(
            lifecycle.deliver_document(delivery, &mut editor),
            Some(FileCompletion::Saved)
        ));
        assert_eq!(
            fs::read_to_string(&path)?,
            format!("\u{feff}\r\n{}", &original[3..])
        );
        assert!(editor.file_identity().expect("identity").modified);
        editor.activate(editor.present().undo.activation.expect("undo"));
        assert!(!editor.file_identity().expect("saved").modified);
        editor
            .source_command(
                &editor.source_input().expect("after undo"),
                SourceCommand::Redo,
            )
            .expect("redo");
        lifecycle.open_menu();
        let save = lifecycle
            .start_save(FileSource::Document(&editor))
            .expect("second save");
        fs::write(&path, "outside change")?;
        assert!(matches!(
            lifecycle.deliver_document(save.execute(files), &mut editor),
            Some(FileCompletion::Failed)
        ));
        let review = lifecycle.review().expect("compare");
        assert_eq!(review.disk(), Some("outside change"));
        assert!(!review.can_replace());
        lifecycle.dismiss();
        assert!(editor.disk_warning().is_some());
        assert_eq!(fs::read_to_string(&path)?, "outside change");
        fs::remove_file(path)
    }

    #[test]
    fn save_as_requires_a_fresh_choice_for_each_occupied_version() -> io::Result<()> {
        use pell_views::operations::{
            FileCompletion, FileKind, FileLifecycle, FileSource::Document, PickerCompletion,
        };
        use pell_views::presentation::{Presenter, SourceCommand};

        let files = files();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("pell-occupied-{}", std::process::id()));
        fs::File::create_new(&path)?.write_all(b"first")?;
        let mut editor = Presenter::untitled();
        let input = editor.source_input().expect("new note");
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("edit");
        let proposed = editor.draft().expect("draft").text().to_owned();
        let mut lifecycle = FileLifecycle::default();
        for expected in ["first", "second"] {
            lifecycle.open_menu();
            let picker = lifecycle
                .start_picker(FileKind::SaveAs, Document(&editor))
                .expect("Save As");
            let PickerCompletion::Job(job) = lifecycle
                .picked(picker, Document(&editor), Ok::<_, ()>(Some(path.clone())))
                .expect("picker result")
            else {
                panic!("expected create attempt");
            };
            assert!(matches!(
                lifecycle.deliver_document(job.execute(files), &mut editor),
                Some(FileCompletion::Failed)
            ));
            let review = lifecycle.review().expect("replacement choice");
            assert!(review.can_replace());
            assert_eq!(review.disk(), Some(expected));
            assert_eq!(review.proposed(), proposed);
            assert_eq!(fs::read_to_string(&path)?, expected);
            let replace = lifecycle
                .confirm_replace(Document(&editor))
                .expect("confirmed replacement");
            if expected == "first" {
                fs::write(&path, "second")?;
                assert!(matches!(
                    lifecycle.deliver_document(replace.execute(files), &mut editor),
                    Some(FileCompletion::Failed)
                ));
                assert_eq!(fs::read_to_string(&path)?, "second");
                assert!(editor.destination().is_none());
                lifecycle.dismiss();
            } else {
                assert!(matches!(
                    lifecycle.deliver_document(replace.execute(files), &mut editor),
                    Some(FileCompletion::Saved)
                ));
                assert_eq!(editor.destination(), Some(path.as_path()));
                assert!(editor.can_save());
                assert_eq!(fs::read_to_string(&path)?, proposed);
            }
        }
        fs::remove_file(path)
    }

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
        let path = std::env::temp_dir().join(name).with_extension("CSV");
        let mut writer = fs::File::create_new(&path)?;
        writer.write_all(&[b'a'; 8191])?;
        writer.write_all("🌱\\xFF".as_bytes())?;
        writer.write_all(b"\xff\0")?;
        drop(writer);
        let mut session = inspect(path.clone());
        load(&mut session);
        let first = [SourceSpan::Text("a".repeat(8191))];
        assert_eq!(session.present().spans, first);
        assert!(session.present().edit_copy.is_none());
        assert_eq!(
            session.present().status,
            "Byte offsets 0–8190 · CSV by extension only"
        );
        session.activate(session.present().navigation[1].activation.expect("next"));
        load(&mut session);
        assert_eq!(
            session.present().spans,
            [
                SourceSpan::Text("🌱\\xFF".into()),
                SourceSpan::Raw(vec![255, 0])
            ]
        );
        assert_eq!(session.present().status, "Byte offsets 8191–8200");
        assert!(session.present().edit_copy.is_none());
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
    fn misleading_tsv_extension_preserves_source_and_bytes() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("pell hint {}.tsv", std::process::id()));
        let source = "\"unterminated,🌱\r\n";
        let mut writer = fs::File::create_new(&path)?;
        writer.write_all(source.as_bytes())?;
        drop(writer);
        let mut session = inspect(path.clone());
        load(&mut session);
        assert_eq!(session.present().spans, [SourceSpan::Text(source.into())]);
        assert_eq!(
            session.present().status,
            format!(
                "Byte offsets 0–{} · TSV by extension only",
                source.len() - 1
            )
        );
        drop(session);
        assert_eq!(fs::read(&path)?, source.as_bytes());
        fs::remove_file(path)
    }

    #[test]
    fn offer_uses_the_inspected_bytes_and_never_writes_back() -> io::Result<()> {
        use pell_views::presentation::{CloseAnswer, SourceCommand};
        let path = std::env::temp_dir().join(format!("pell-copy-{}", std::process::id()));
        let original = "\u{feff}Orø\r\n🌱\re\u{301}\n日本";
        fs::File::create_new(&path)?.write_all(original.as_bytes())?;
        let mut inspection = inspect(path.clone());
        assert!(inspection.present().edit_copy.is_none());
        load(&mut inspection);
        let (control, notice) = inspection.present().edit_copy.expect("complete UTF-8");
        assert_eq!(control.label, "Edit a copy");
        assert_eq!(notice, "Edits apply to a separate copy.");
        assert!(inspection.file_details().is_some());
        let intent = control.activation.expect("offer");
        // A later disk change must neither supply nor receive editor content.
        fs::write(&path, "other version")?;
        let mut editor = inspection.promote(intent).expect("current ticket");
        assert!(inspection.promote(intent).is_none());
        assert!(inspection.take_read().is_none());
        assert!(inspection.file_details().is_none());
        assert!(editor.destination().is_none());
        let input = editor.source_input().expect("body");
        assert_eq!(input.text, &original[3..]);
        editor
            .source_command(&input, SourceCommand::Newline)
            .expect("enter");
        assert_eq!(
            editor.source_input().expect("edited").text,
            format!("\r\n{}", &original[3..])
        );
        let request = editor.request_close().expect("dirty");
        assert!(!editor.answer_close(&request, CloseAnswer::Cancel));
        editor.activate(editor.present().undo.activation.expect("undo"));
        assert!(editor.request_close().is_none());
        assert_eq!(
            editor.source_input().expect("restored").text,
            &original[3..]
        );
        assert_eq!(fs::read(&path)?, b"other version");
        fs::remove_file(path)
    }

    #[test]
    fn only_complete_safe_first_pages_offer_editing() -> io::Result<()> {
        let path = std::env::temp_dir().join(format!("pell-offer-{}", std::process::id()));
        for (bytes, eligible) in [
            (vec![], true),
            ("\u{feff}".as_bytes().to_vec(), true),
            (vec![b'a'; EDITABLE_LIMIT], true),
            (vec![b'a'; EDITABLE_LIMIT + 1], false),
            (vec![0xff], false),
            (vec![0], false),
        ] {
            fs::File::create_new(&path)?.write_all(&bytes)?;
            let mut inspection = inspect(path.clone());
            load(&mut inspection);
            assert_eq!(inspection.present().edit_copy.is_some(), eligible);
            drop(inspection);
            fs::remove_file(&path)?;
        }
        Ok(())
    }

    #[test]
    fn missing_path_is_a_read_failure() {
        let mut session = inspect(PathBuf::new());
        load(&mut session);
        assert_eq!(session.present().status, "Could not read the file.");
        assert!(session.present().edit_copy.is_none());
        assert!(
            session
                .present()
                .navigation
                .iter()
                .all(|item| item.activation.is_none())
        );
    }
}
