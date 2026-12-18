use pell_views::{
    operations::{CreateReceipt, FileDelivery, FileJob, FileOutcome, FileSource, Picker},
    presentation::Presenter,
};
use std::path::Path;

pub fn job(id: u64, source: FileSource<'_>, save: bool, path: &str) -> FileJob {
    Picker::start(id, source, save)
        .expect("picker")
        .picked(id, source, Ok::<_, ()>(Some(path.into())))
        .expect("current")
        .expect("selection")
}

pub fn receipt(delivery: FileDelivery, id: u64, path: &str, p: &Presenter) -> CreateReceipt {
    let Some(Ok(FileOutcome::Written(receipt))) =
        delivery.finish(id, Some(Path::new(path)), FileSource::Document(p))
    else {
        panic!("expected successful create")
    };
    receipt
}
