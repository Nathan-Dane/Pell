use super::Place;

pub const ALL_PLACES: &str = "Folders and collections";
pub const COLLECTION: &str = "Collection";
pub const REFERENCE: &str = "Reference";
pub const MISSING_FILE: &str = "Storm log.md";
pub const MISSING: &str = "Missing file";
pub const RECONNECT: &str = "Reconnect…";
pub const RECONNECT_TITLE: &str = "Reconnect Storm log.md";
pub const CHOOSE_FILE: &str = "Choose the file it should open";
pub const RECONNECTED: &str = "Reference reconnected";
pub const ROW_OPTIONS: &str = "Options";

pub fn place(place: Place) -> &'static str {
    match place {
        Place::Survey => "Coastal survey",
        Place::Harbor => "Harbor station",
        Place::Island => "Island station",
        Place::Journal => "Winter journal",
        Place::Archive => "Field archive",
    }
}
