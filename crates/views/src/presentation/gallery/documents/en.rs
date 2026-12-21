use super::Sample;

pub const QUIT_SAMPLE: &str = "Quit sample";
pub const SAMPLE_COMMANDS: &str = "Sample commands";
pub const SIMULATE_EDIT: &str = "Simulate Harbor edit";
pub const SELECT_PASSAGE: &str = "Select sample passage";
pub const CLEAR_READING_SELECTION: &str = "Clear selection";
pub const WRAP_LINES: &str = "Wrap lines";
pub const ZOOM_IN: &str = "Zoom in";
pub const ZOOM_OUT: &str = "Zoom out";
pub const RESET_ZOOM: &str = "Reset zoom";
pub const QUIT_TITLE: &str = "Discard changes before quitting?";
pub const DISCARD_AND_QUIT: &str = "Discard and quit";
pub const DISCARD_AND_CONTINUE: &str = "Discard and continue";
pub const FAIL_CHECKPOINT: &str = "Simulate checkpoint failure";
pub const CHECKPOINT_WARNING: &str = "Local backup service failed.";
pub const RETRY_CHECKPOINT: &str = "Retry backup";

pub fn quit_progress(position: usize, total: usize) -> String {
    format!("Document {position} of {total}")
}
pub fn compact_sample_label(sample: Sample) -> &'static str {
    match sample {
        Sample::Single => "One",
        Sample::Many => "Many",
    }
}
