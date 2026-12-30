//! Name previews and the lifecycle of the Files naming row. The shared field
//! owns the editable text, selection, and input method state.

use std::{collections::HashSet, ops::Range};

/// Chooses the extension for the initial suggestion.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    File,
    Folder,
}

impl Kind {
    /// Suggest the first free name from a localized stem and a sibling
    /// snapshot, ignoring ASCII case. Scan large snapshots off the input
    /// thread. The range selects the suggested stem in UTF-8 bytes.
    pub fn suggest<'a>(
        self,
        stem: &str,
        siblings: impl IntoIterator<Item = &'a str>,
    ) -> (String, Range<usize>) {
        let extension = match self {
            Self::File => ".txt",
            Self::Folder => "",
        };
        let occupied: HashSet<usize> = siblings
            .into_iter()
            .filter_map(|name| suggestion_number(name, stem, extension))
            .collect();
        let mut number = 1;
        while occupied.contains(&number) {
            number += 1;
        }
        let mut name = if number == 1 {
            stem.to_owned()
        } else {
            format!("{stem} {number}")
        };
        let selected = 0..name.len();
        name.push_str(extension);
        (name, selected)
    }
}

fn suggestion_number(name: &str, stem: &str, extension: &str) -> Option<usize> {
    let (prefix, rest) = name.split_at_checked(stem.len())?;
    let (number, suffix) = rest.split_at_checked(rest.len().checked_sub(extension.len())?)?;
    if !prefix.eq_ignore_ascii_case(stem) || !suffix.eq_ignore_ascii_case(extension) {
        return None;
    }
    if number.is_empty() {
        return Some(1);
    }
    let digits = number.strip_prefix(' ')?;
    if !matches!(digits.as_bytes().first(), Some(b'1'..=b'9')) {
        return None;
    }
    digits.parse().ok().filter(|&value| value >= 2)
}

/// Selects the preview rules independently of the platform running the view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Platform {
    Linux,
    Mac,
    Windows,
}

/// The first name problem to show. A forbidden control character has no
/// printable form and should be described without displaying the character.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Problem {
    Empty,
    Forbidden(char),
    DotEntry,
    TrailingDotOrSpace,
    Reserved,
    TooLong,
    Taken,
    /// The destination rejected a name that passed the preview.
    Invalid,
}

/// Trim outer spaces and check one component against the platform preview
/// and the current listing. Use an in-memory lookup of exact sibling names
/// for `is_taken`. The destination decides case, Unicode equivalence and
/// volume-specific limits.
pub fn validate(
    text: &str,
    platform: Platform,
    is_taken: impl FnOnce(&str) -> bool,
) -> Result<&str, Problem> {
    const LIMIT: usize = 255;
    let name = text.trim_matches(' ');
    if name.is_empty() {
        return Err(Problem::Empty);
    }
    if let Some(ch) = name.chars().find(|&ch| {
        matches!(ch, '/' | '\0')
            || (platform == Platform::Mac && ch == ':')
            || (platform == Platform::Windows
                && (matches!(ch, '<' | '>' | ':' | '"' | '\\' | '|' | '?' | '*')
                    || ch.is_control()))
    }) {
        return Err(Problem::Forbidden(ch));
    }
    if matches!(name, "." | "..") {
        return Err(Problem::DotEntry);
    }
    if platform == Platform::Windows {
        if name.ends_with(['.', ' ']) {
            return Err(Problem::TrailingDotOrSpace);
        }
        if windows_reserved(name) {
            return Err(Problem::Reserved);
        }
    }
    let length = match platform {
        Platform::Linux => name.len(),
        Platform::Mac => name.chars().count(),
        Platform::Windows => name.encode_utf16().count(),
    };
    if length > LIMIT {
        return Err(Problem::TooLong);
    }
    if is_taken(name) {
        return Err(Problem::Taken);
    }
    Ok(name)
}

fn windows_reserved(name: &str) -> bool {
    let stem = name.split_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        matches!(
            stem.strip_prefix(prefix),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
        )
    })
}

/// Presentation state for one mounted naming row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Preparing,
    /// Enter arrived before the folder capture was ready.
    GettingReady,
    Ready,
    /// The folder became ready after an early Enter.
    PressEnter,
    /// The capture was invalidated. A new Enter is needed once ready.
    FilesChanged {
        ready: bool,
    },
    Submitting,
    LeftAfterSubmit,
    Rejected(Problem),
    Closed,
}

/// One naming session. The host checks folder capture and operation identities
/// before delivering replies here, and owns submission admission and work.
#[derive(Default)]
pub struct Entry {
    state: State,
}

impl Entry {
    /// Read the row state without changing the shared field.
    pub fn state(&self) -> State {
        self.state
    }

    /// The current folder capture completed. This never submits a name.
    pub fn folder_ready(&mut self) {
        self.state = match self.state {
            State::Preparing => State::Ready,
            State::GettingReady => State::PressEnter,
            State::FilesChanged { .. } => State::FilesChanged { ready: true },
            state => state,
        };
    }

    /// The capture needs replacing. Keep the mounted shared field.
    pub fn folder_changed(&mut self) {
        if !matches!(
            self.state,
            State::Submitting | State::LeftAfterSubmit | State::Closed
        ) {
            self.state = State::FilesChanged { ready: false };
        }
    }

    /// Call on committed text edits to clear a destination rejection.
    pub fn edited(&mut self) {
        if matches!(self.state, State::Rejected(_)) {
            self.state = State::Ready;
        }
    }

    /// Handle a fresh Enter event from the focused shared field once the host
    /// permits submission. Pass its submittable text, or `None` during
    /// composition or pending paste. Enter that belongs to the input method
    /// and held-key repeats stay with the input handler. Only
    /// `Ok(Some(name))` starts an attempt.
    pub fn enter<'a>(
        &mut self,
        text: Option<&'a str>,
        platform: Platform,
        is_taken: impl FnOnce(&str) -> bool,
    ) -> Result<Option<&'a str>, Problem> {
        let Some(text) = text else {
            return Ok(None);
        };
        match self.state {
            State::Submitting | State::LeftAfterSubmit | State::Closed => Ok(None),
            State::Preparing | State::GettingReady => {
                self.state = State::GettingReady;
                Ok(None)
            }
            State::FilesChanged { ready: false } => Ok(None),
            State::Ready
            | State::PressEnter
            | State::FilesChanged { ready: true }
            | State::Rejected(_) => {
                let name = validate(text, platform, is_taken)?;
                self.state = State::Submitting;
                Ok(Some(name))
            }
        }
    }

    /// Cancel or move focus away within the window, including Tab and presses
    /// elsewhere. On app deactivation keep the field. Leaving an in-flight
    /// entry records that the result must leave focus alone.
    pub fn leave(&mut self) {
        self.state = match self.state {
            State::Submitting | State::LeftAfterSubmit => State::LeftAfterSubmit,
            _ => State::Closed,
        };
    }

    /// Settle the attempt. Supply a problem only for a definite name refusal
    /// before creation. If still focused, keep the same field editable. All
    /// other results end the session.
    pub fn finish(&mut self, rejection: Option<Problem>) {
        self.state = match self.state {
            State::Submitting => rejection.map_or(State::Closed, State::Rejected),
            State::LeftAfterSubmit => State::Closed,
            state => state,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::field::{Field, MAX_BYTES};

    fn enter<'a>(entry: &mut Entry, text: &'a str) -> Result<Option<&'a str>, Problem> {
        entry.enter(Some(text), Platform::Mac, |_| false)
    }

    #[test]
    fn suggestions_fill_gaps_and_select_the_stem() {
        assert_eq!(
            Kind::File.suggest("Untitled", []),
            ("Untitled.txt".into(), 0..8)
        );
        assert_eq!(
            Kind::File.suggest(
                "Untitled",
                [
                    "untitled.TXT",
                    "UNTITLED 3.txt",
                    "Untitled 02.txt",
                    "Untitled 2.md"
                ],
            ),
            ("Untitled 2.txt".into(), 0..10)
        );
        assert_eq!(
            Kind::Folder.suggest("New folder", ["new FOLDER", "New folder 2"]),
            ("New folder 3".into(), 0..12)
        );
        let (name, selected) = Kind::File.suggest("無題", []);
        assert_eq!(&name[selected], "無題");
    }

    #[test]
    fn platform_checks_report_the_first_problem() {
        use Platform::{Linux, Mac, Windows};
        for platform in [Linux, Mac, Windows] {
            for (name, problem) in [
                (" ", Problem::Empty),
                ("a/b", Problem::Forbidden('/')),
                ("a\0b", Problem::Forbidden('\0')),
                (" . ", Problem::DotEntry),
                ("..", Problem::DotEntry),
            ] {
                assert_eq!(validate(name, platform, |_| false), Err(problem));
            }
            assert_eq!(validate(" note ", platform, |_| false), Ok("note"));
            assert_eq!(
                validate(".hidden.foo", platform, |_| false),
                Ok(".hidden.foo")
            );
            assert_eq!(
                validate(" note ", platform, |name| name == "note"),
                Err(Problem::Taken)
            );
        }
        assert_eq!(validate("a:b", Linux, |_| false), Ok("a:b"));
        assert_eq!(
            validate("a:b", Mac, |_| false),
            Err(Problem::Forbidden(':'))
        );
        for ch in ['<', '>', ':', '"', '\\', '|', '?', '*', '\t'] {
            assert_eq!(
                validate(&format!("a{ch}b"), Windows, |_| false),
                Err(Problem::Forbidden(ch))
            );
        }
        assert_eq!(
            validate("name. ", Windows, |_| false),
            Err(Problem::TrailingDotOrSpace)
        );
        for name in ["nul.txt", "con .csv", "pRn", "COM9", "lpt².md", "CONOUT$"] {
            assert_eq!(validate(name, Windows, |_| false), Err(Problem::Reserved));
        }
        assert_eq!(validate("COM10", Windows, |_| false), Ok("COM10"));
    }

    #[test]
    fn limit_counts_platform_units() {
        for (platform, at_limit, over_limit) in [
            (Platform::Linux, "é".repeat(127) + "a", "é".repeat(128)),
            (Platform::Mac, "界".repeat(255), "界".repeat(256)),
            (Platform::Windows, "😀".repeat(127) + "a", "😀".repeat(128)),
        ] {
            assert_eq!(
                validate(&at_limit, platform, |_| false),
                Ok(at_limit.as_str())
            );
            assert_eq!(
                validate(&over_limit, platform, |_| false),
                Err(Problem::TooLong)
            );
        }
    }

    #[test]
    fn early_enter_and_capture_replacement_require_a_fresh_enter() {
        let mut entry = Entry::default();
        assert_eq!(enter(&mut entry, " Untitled.txt "), Ok(None));
        assert_eq!(entry.state(), State::GettingReady);
        entry.folder_ready();
        assert_eq!(entry.state(), State::PressEnter);
        entry.folder_changed();
        assert_eq!(enter(&mut entry, " Untitled.txt "), Ok(None));
        entry.folder_ready();
        assert_eq!(entry.state(), State::FilesChanged { ready: true });
        assert_eq!(
            enter(&mut entry, " Untitled.txt "),
            Ok(Some("Untitled.txt"))
        );
        assert_eq!(enter(&mut entry, " Untitled.txt "), Ok(None));
    }

    #[test]
    fn unavailable_input_and_invalid_text_do_not_submit() {
        let mut entry = Entry::default();
        let (name, selected) = Kind::File.suggest("Untitled", []);
        let mut field = Field::new(&name, MAX_BYTES).expect("suggestion");
        field
            .select(&field.target(), selected.start, selected.end)
            .expect("stem selection");
        field
            .mark(&field.target(), None, "字", None)
            .expect("composition");
        entry.folder_ready();
        assert_eq!(
            entry.enter(field.submittable(), Platform::Mac, |_| false),
            Ok(None)
        );
        field.unmark(&field.target()).expect("commit composition");
        assert_eq!(
            entry.enter(field.submittable(), Platform::Mac, |name| name == "字.txt"),
            Err(Problem::Taken)
        );
        assert_eq!(entry.state(), State::Ready);
        assert_eq!(entry.enter(None, Platform::Mac, |_| false), Ok(None)); // Pending paste.
        assert_eq!(
            entry.enter(field.submittable(), Platform::Mac, |_| false),
            Ok(Some("字.txt"))
        );
    }

    #[test]
    fn leaving_never_submits_and_records_focus_moving_during_submission() {
        for ready in [false, true] {
            let mut entry = Entry::default();
            if ready {
                entry.folder_ready();
            }
            entry.leave();
            entry.folder_ready();
            assert_eq!(enter(&mut entry, "Changed.txt"), Ok(None));
            assert_eq!(entry.state(), State::Closed);
        }
        let mut entry = Entry::default();
        entry.folder_ready();
        assert_eq!(enter(&mut entry, "name"), Ok(Some("name")));
        entry.leave();
        assert_eq!(entry.state(), State::LeftAfterSubmit);
        assert_eq!(enter(&mut entry, "name"), Ok(None));
        entry.finish(Some(Problem::Taken));
        assert_eq!(entry.state(), State::Closed);
    }

    #[test]
    fn focused_name_refusal_allows_a_fresh_enter_but_unknown_closes() {
        let mut entry = Entry::default();
        entry.folder_ready();
        assert_eq!(enter(&mut entry, "name"), Ok(Some("name")));
        entry.finish(Some(Problem::Taken));
        assert_eq!(entry.state(), State::Rejected(Problem::Taken));
        entry.edited();
        assert_eq!(entry.state(), State::Ready);
        assert_eq!(enter(&mut entry, "other"), Ok(Some("other")));
        entry.finish(None);
        entry.folder_ready();
        assert_eq!(entry.state(), State::Closed);
    }
}
