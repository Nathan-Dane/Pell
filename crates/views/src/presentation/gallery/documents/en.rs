pub const QUIT_SAMPLE: &str = "Quit sample";
pub const SAMPLE_COMMANDS: &str = "Sample commands";
pub const QUIT_TITLE: &str = "Discard changes before quitting?";
pub const DISCARD_AND_QUIT: &str = "Discard and quit";
pub const FAIL_CHECKPOINT: &str = "Simulate checkpoint failure";
pub const CHECKPOINT_WARNING: &str = "Local draft backup failed.";
pub const RETRY_CHECKPOINT: &str = "Retry checkpoint";

pub fn remaining_modified(count: usize) -> String {
    if count == 1 {
        "1 modified document remaining".to_owned()
    } else {
        format!("{count} modified documents remaining")
    }
}
