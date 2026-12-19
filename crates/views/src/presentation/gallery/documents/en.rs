pub const QUIT_SAMPLE: &str = "Quit sample";
pub const QUIT_TITLE: &str = "Review modified document before quitting";
pub const FAIL_CHECKPOINT: &str = "Simulate checkpoint failure";
pub const CHECKPOINT_WARNING: &str = "Pell could not back up the example drafts locally.";
pub const RETRY_CHECKPOINT: &str = "Retry checkpoint";

pub fn remaining_modified(count: usize) -> String {
    if count == 1 {
        "1 modified document remaining".to_owned()
    } else {
        format!("{count} modified documents remaining")
    }
}
