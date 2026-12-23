use super::Repository;

pub const BRANCH: &str = "main";
pub const TITLE: &str = "Git";
/// Beside every Git control, since none of them reaches a real repository.
pub const SIMULATED: &str = "Simulated";
pub const NOT_REPOSITORY: &str = "Not a Git repository";
pub const NO_CHANGES: &str = "No changes";
pub const STAGE_ALL: &str = "Stage all";
pub const UNSTAGE_ALL: &str = "Unstage all";
pub const MESSAGE: &str = "Commit message";
pub const COMMIT: &str = "Commit";
pub const UNSAVED: &str = "Unsaved edits are not included";

fn changed(repository: &Repository) -> String {
    match repository.changes().len() {
        0 => "no changes".to_owned(),
        1 => "1 changed file".to_owned(),
        count => format!("{count} changed files"),
    }
}

/// The second line of the Git row, which says that nothing here is real.
pub fn status(repository: &Repository) -> String {
    let changed = match repository.changes().len() {
        0 => NO_CHANGES.to_owned(),
        _ => changed(repository),
    };
    format!("{changed} · {SIMULATED}")
}

/// Commits to receive and to send. The row's accessible name spells them out.
pub fn transfers(repository: &Repository) -> String {
    format!("↓{} ↑{}", repository.incoming(), repository.outgoing())
}

pub fn summary(repository: &Repository) -> String {
    format!(
        "{BRANCH}, {}, {} incoming, {} outgoing",
        changed(repository),
        repository.incoming(),
        repository.outgoing()
    )
}

pub fn button(repository: &Repository) -> String {
    format!("{TITLE}, {SIMULATED}, {}", summary(repository))
}

pub fn change(name: &str, staged: bool) -> String {
    format!("{name}, {}", if staged { "staged" } else { "not staged" })
}

pub fn committed(files: usize) -> String {
    if files == 1 {
        "Committed 1 file".to_owned()
    } else {
        format!("Committed {files} files")
    }
}
