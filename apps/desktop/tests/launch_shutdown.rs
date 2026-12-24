//! Keep process-wide document shutdown separate from other desktop sessions.
//! Preserve the original test path for Cargo filters.
mod source {
    mod tests {
        use pell_views::{
            presentation::files::Files,
            surface::{Builtin, PLAIN_TEXT},
        };
        use std::{
            fs::{self, File},
            io::{self, Write},
        };

        static FORMATS: &[Builtin] = &[
            Builtin::Plain(&PLAIN_TEXT),
            Builtin::Plain(&pell_format_csv::DEFAULT.format),
            Builtin::Plain(&pell_format_tsv::DEFAULT.format),
        ];

        #[test]
        fn launch_window_failure_releases_a_queued_document_before_shutdown() -> io::Result<()> {
            const NOTE: &str = "\u{feff}港\r\n🌱\re\u{301}\n";
            let path = std::env::temp_dir().join(format!("pell-launch-{}.txt", std::process::id()));
            File::create_new(&path)?.write_all(NOTE.as_bytes())?;
            let resources = pell_actions::DocumentResources::start()?;
            let (launch, read) = pell_ui::FileLaunch::prepare(path.clone());
            std::thread::spawn(move || read(Files::native(FORMATS)))
                .join()
                .expect("read");
            drop(launch);
            resources.shutdown()?;
            let disk = fs::read(&path)?;
            fs::remove_file(path)?;
            assert_eq!(disk, NOTE.as_bytes());
            pell_actions::DocumentResources::start()?.shutdown()
        }
    }
}
