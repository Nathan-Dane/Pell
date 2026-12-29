use super::*;
use crate::table_style::*;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

const fn descriptor(id: &'static str, delimiter: u8) -> pell_format_tabular::Delimited {
    pell_format_tabular::Delimited {
        format: pell_format_core::Format {
            id,
            extensions: &[],
        },
        delimiter,
        quote: Some(b'"'),
        alternates: b";",
    }
}
const CSV: Builtin = Builtin::Delimited(&descriptor("csv", b','));
const SEMICOLON_CSV: Builtin = Builtin::Delimited(&descriptor("csv", b';'));
const RECORDS: Builtin = Builtin::Delimited(&descriptor("records", b','));
const TSV: Builtin = Builtin::Delimited(&descriptor("tsv", b'\t'));

fn record_as(window: &mut WindowSessions, path: PathBuf, verified: bool) -> bool {
    use crate::presentation::files::DiskVersion;
    const FORMATS: &[Builtin] = &[
        Builtin::Delimited(&pell_format_tabular::Delimited {
            format: pell_format_core::Format {
                id: "csv",
                extensions: &["csv"],
            },
            ..descriptor("csv", b',')
        }),
        Builtin::Delimited(&pell_format_tabular::Delimited {
            format: pell_format_core::Format {
                id: "tsv",
                extensions: &["tsv"],
            },
            ..descriptor("tsv", b'\t')
        }),
        Builtin::Plain(&crate::surface::PLAIN_TEXT),
    ];
    let Some(Screen::Example(editor)) = window.active_mut() else {
        panic!("editor")
    };
    let mut draft = editor.draft().expect("table draft");
    let version = DiskVersion::fixture(draft.text(), 1);
    assert!(draft.verify_write(&version));
    // Identical bytes from a different capture must be refused.
    let delivered = if verified {
        version
    } else {
        DiskVersion::fixture(draft.text(), 1)
    };
    editor.record_save(draft, path, Some(delivered), FORMATS, false)
}

#[test]
fn save_as_reconciles_retained_table_appearance_on_mount_and_return() {
    use crate::presentation::{Presenter, gallery_table};
    let dir = Scratch::new();
    for (name, background) in [("plain.txt", false), ("unknown.xyz", true)] {
        let mut window = gallery_table::small_session();
        let id = window.active_id().expect("tab");
        assert!(record_as(&mut window, dir.0.join("original.csv"), true));
        let original = Target::mounted(window.active().expect("table")).expect("CSV");
        assert_eq!(original.kind(), "csv");
        let mut grid = window.active_table_mut().expect("retained grid");
        let index = grid.index_key();
        grid.set_style(Preset::Grid.style());

        assert!(!record_as(&mut window, dir.0.join(name), false));
        let (target, changed) = Target::reconcile(&mut window);
        assert!(target == Some(original) && !changed);
        assert_eq!(
            window.active_table_mut().expect("table").style(),
            &Preset::Grid.style()
        );

        assert!(record_as(&mut window, dir.0.join(name), true));
        if background {
            window.add(Screen::Example(Presenter::untitled()));
            assert!(window.activate(id));
        }
        assert!(Target::mounted(window.active().expect("table")).is_none());
        let (target, changed) = Target::reconcile(&mut window);
        assert!(target.is_none() && changed);
        assert!(!Target::reconcile(&mut window).1);
        let grid = window.active_table_mut().expect("same grid");
        assert_eq!(grid.index_key(), index);
        assert_eq!(grid.style(), &Preset::Plain.style());
        assert!(!window.active().expect("saved").dirty());
    }
}

#[test]
fn save_as_to_supported_type_selects_its_library_despite_retained_dialect() {
    let dir = Scratch::new();
    let mut window = crate::presentation::gallery_table::small_session();
    assert!(record_as(&mut window, dir.0.join("original.csv"), true));
    let path = dir.0.join("other.tsv");
    let mut book = dir.open();
    apply(&mut book, &dir.file("other.tsv", TSV), pick("grid"));
    assert!(record_as(&mut window, path, true));
    let (target, changed) = Target::reconcile(&mut window);
    let target = target.expect("TSV");
    assert!(!changed);
    assert_eq!(target.kind(), "tsv");
    assert_eq!(
        window
            .active_table_mut()
            .expect("table")
            .index_key()
            .dialect
            .delimiter,
        b','
    );
    assert_eq!(show(&book, &target).style, Preset::Grid.style());
}

#[test]
fn registered_table_styles_preserve_legacy_overrides_and_separate_matching_dialects() {
    let dir = Scratch::new();
    let mut book = dir.open();
    let path = dir.0.join("original.csv");
    // Build the old key independently of the registered format mapping.
    for (kind, registered, label, name, preset) in [
        ("csv", SEMICOLON_CSV, "CSV", "card", Preset::Card),
        ("tsv", TSV, "TSV", "grid", Preset::Grid),
    ] {
        let mut hash = Sha256::new();
        hash.update(b"pell/table/v1\0");
        hash.update(kind.as_bytes());
        #[cfg(not(windows))]
        hash.update(path.as_os_str().as_encoded_bytes());
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            for word in path.as_os_str().encode_wide() {
                hash.update(word.to_le_bytes());
            }
        }
        let legacy = Target(pell_actions::styles::Target {
            family: key("tables"),
            kind: key(kind),
            fallback: key("plain"),
            file: u128::from_be_bytes(hash.finalize()[..16].try_into().expect("128 bits")),
        });
        apply(&mut book, &legacy, pick(name));
        let target = Target::file(&path, registered).expect("registered table");
        assert_eq!(target.kind(), kind);
        assert_eq!(labels::files(target.kind()), format!("{label} files"));
        assert_eq!(show(&dir.open(), &target).style, preset.style());
    }
    let csv = dir.file("original.csv", CSV);
    assert_eq!(show(&book, &csv).style, Preset::Card.style());
    apply(&mut book, &csv, Intent::Type);
    let third = dir.file("original.csv", RECORDS);
    assert_eq!(third.kind(), "records");
    assert_eq!(show(&dir.open(), &third).style, Preset::Plain.style());
    assert!(Target::file(&path, Builtin::Plain(&crate::surface::PLAIN_TEXT)).is_none());
    assert!(Target::file(Path::new("relative.csv"), CSV).is_none());
    assert!(
        Target::mounted(&Screen::Example(crate::presentation::Presenter::untitled())).is_none()
    );
}

#[test]
fn native_save_as_rebinds_table_defaults_only_on_checked_success() {
    use crate::{
        operations::{FileCompletion, FileKind, FileLifecycle, FileSource, PickerCompletion},
        presentation::files::{Files, Opened},
        surface::Display,
    };
    const TYPES: &[Builtin] = &[
        Builtin::Delimited(&pell_format_tabular::Delimited {
            format: pell_format_core::Format {
                id: "csv",
                extensions: &["csv"],
            },
            ..descriptor("csv", b',')
        }),
        Builtin::Delimited(&pell_format_tabular::Delimited {
            format: pell_format_core::Format {
                id: "ledger",
                extensions: &["ledger"],
            },
            ..descriptor("ledger", b',')
        }),
    ];
    let dir = Scratch::new();
    let files = Files::native(TYPES);
    let open = |path| {
        let Some(Opened::Editable(p)) = files.open(path) else {
            panic!("editor")
        };
        assert_eq!(p.shown().expect("display").display, Display::Table);
        Screen::Example(p)
    };
    let original = dir.0.join("original.LEDGER");
    let csv = dir.0.join("copy.csv");
    let bytes = b"\xef\xbb\xbfItem,Note\r\n1,\"two,three\"\n2,end\r\n";
    fs::write(&original, bytes).expect("ledger");
    let mut screen = open(original.clone());
    let ledger = Target::mounted(&screen).expect("ledger");
    assert_eq!(labels::files(ledger.kind()), "LEDGER files");
    let mut book = dir.open();
    apply(&mut book, &ledger, pick("grid"));
    apply(&mut book, &ledger, Intent::Type);
    let save = |screen: &mut Screen| {
        let Screen::Example(p) = screen else {
            panic!("editor")
        };
        let mut flow = FileLifecycle::default();
        flow.open_menu();
        let picker = flow
            .start_picker(FileKind::SaveAs, FileSource::Document(p))
            .expect("picker");
        let Some(PickerCompletion::Job(job)) = flow.picked(
            picker,
            FileSource::Document(p),
            Ok::<_, ()>(Some(csv.clone())),
        ) else {
            panic!("save")
        };
        flow.deliver_document(job.execute(files), p)
            .expect("delivery")
    };
    fs::write(&csv, [0xff]).expect("unreadable destination");
    assert!(matches!(save(&mut screen), FileCompletion::Failed));
    assert!(Target::mounted(&screen) == Some(ledger));
    assert_eq!(fs::read(&csv).expect("untouched"), [0xff]);
    fs::remove_file(&csv).expect("clear destination");
    assert!(matches!(save(&mut screen), FileCompletion::Saved));
    let target = Target::mounted(&screen).expect("csv");
    assert_eq!(target.kind(), "csv");
    assert!(Target::mounted(&open(csv.clone())) == Some(target.clone()));
    assert_eq!(show(&dir.open(), &target).style, Preset::Plain.style());
    let sibling = dir.0.join("other.ledger");
    fs::write(&sibling, bytes).expect("sibling");
    let other = Target::mounted(&open(sibling)).expect("ledger sibling");
    assert_eq!(show(&dir.open(), &other).style, Preset::Grid.style());
    apply(&mut book, &target, pick("card"));
    apply(&mut book, &target, Intent::Type);
    let alternate = dir.0.join("alternate.csv");
    fs::write(&alternate, "Item;Note\n1;one\n2;two\n").expect("semicolon csv");
    let alternate = Target::mounted(&open(alternate)).expect("csv sibling");
    assert_eq!(show(&dir.open(), &alternate).style, Preset::Card.style());
    assert_eq!(show(&dir.open(), &other).style, Preset::Grid.style());
    for path in [original, csv] {
        assert_eq!(fs::read(path).expect("exact bytes"), bytes);
    }
}

#[test]
fn delayed_style_close_routes_one_failure_and_retires_replaced_sessions() {
    let dir = Scratch::new();
    let file = dir.file("a.csv", CSV);
    let owner = (OpenId::new(), file.clone());
    let other = (OpenId::new(), dir.file("b.csv", CSV));
    let reopened = (OpenId::new(), file.clone());
    let mut book = dir.open();
    for (active, session, panel, closing, success, current, expected) in [
        (&owner, 1, true, true, false, true, Outcome::Panel),
        (&owner, 1, false, true, false, true, Outcome::Notice),
        (&owner, 2, false, false, false, false, Outcome::Remember),
        (&other, 2, true, true, false, false, Outcome::Notice),
        (&reopened, 2, true, true, false, false, Outcome::Panel),
        (&owner, 2, false, true, true, false, Outcome::Close),
        (&owner, 1, true, false, true, true, Outcome::Saved),
    ] {
        let mut write = Publication::start(owner.clone(), 1);
        if closing {
            write.defer_close();
        }
        let (live, outcome) = write.finish(&mut book, Some(active), session, panel, success);
        assert_eq!((live, outcome), (current, expected));
    }
}

#[test]
fn delayed_style_picks_stop_on_first_or_final_conflict_and_rollback_before_close() {
    for fail_first in [true, false] {
        let dir = Scratch::new();
        let file = dir.file("a.csv", CSV);
        let owner = (OpenId::new(), file.clone());
        let mut book = dir.open();
        let panel = show(&book, &file);
        let Offer::Start(Some(queue)) = panel.offer(&pick("grid"), false, None) else {
            panic!("first pick")
        };
        let mut write = Publication::start(owner.clone(), 1);
        assert!(matches!(
            panel.offer(&Intent::Reset, true, Some(&queue)),
            Offer::Ignore
        ));
        for next in ["bold", "card"] {
            assert!(matches!(
                panel.offer(&pick(next), true, Some(&queue)),
                Offer::Queued
            ));
        }
        if fail_first {
            write.defer_close();
            apply(&mut dir.open(), &file, pick("striped"));
        }
        let mut result = book.apply(&panel, pick("grid"));
        if let Some(last) = queue.next_after(&result) {
            assert!(!fail_first);
            assert!(last == Reference::BuiltIn(key("card")));
            write.defer_close();
            apply(&mut dir.open(), &file, pick("striped"));
            result = book.apply(&show(&book, &file), Intent::Pick(last));
        }
        assert_eq!(result, Err(Error::Stale));
        assert!(queue.next_after(&result).is_none());
        assert_eq!(
            write.finish(&mut book, None, 2, false, result.is_ok()),
            (false, Outcome::Notice)
        );
        let restored = show(&book, &file);
        assert!(!restored.can_undo);
        assert_eq!(
            restored.style,
            if fail_first {
                Preset::Plain
            } else {
                Preset::Grid
            }
            .style()
        );
        assert_eq!(show(&dir.open(), &file).style, Preset::Striped.style());
    }
}

#[test]
fn validation_never_offers_reload_or_adds_a_prompt_stop() {
    for error in [Error::NameTaken, Error::Invalid] {
        let failure = Failure::publication(&error);
        assert!(failure.validation());
        assert!(!failure.reload_available(true));
        assert!(!failure.reload_available(false));
    }
    for failure in [
        Failure::publication(&Error::Stale),
        Failure::publication(&Error::Busy),
        Failure::Unavailable,
        Failure::Spacing,
    ] {
        assert!(!failure.validation());
        assert!(!failure.reload_available(true));
        assert!(failure.reload_available(false));
    }
    assert!(!Failure::Reopen.reload_available(false));
}

#[test]
fn font_search_only_submits_listed_results_and_marks_current_choices() {
    let mut style = Preset::Plain.style();
    let installed = ["Acme".into(), "Acme Serif".into(), ".Hidden".into()];
    let list = |s: &Style, role, query| font_entries(s, Part::Rows, Some(role), &installed, query);
    for query in ["", "ac", "Hidden", "missing"] {
        assert!(submitted_font(&list(&style, Role::Row, query), query).is_none());
    }
    for (query, expected) in [
        ("Acme", Font::Family("Acme".into())),
        ("me ser", Font::Family("Acme Serif".into())),
        ("Serif", Font::Serif),
    ] {
        let entries = list(&style, Role::Row, query);
        style = submitted_font(&entries, query).expect("listed font for search query");
        assert_eq!(style.row.font, expected);
        let all = list(&style, Role::Row, "");
        let selected: Vec<_> = all.iter().filter(|e| e.selected).collect();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].family.as_ref(), Some(&expected));
    }
    let linked = list(&style, Role::Number, "");
    assert_eq!(linked.iter().filter(|e| e.selected).count(), 1);
    assert!(linked.iter().any(|e| e.selected && e.family.is_none()));
    let rows = groups(&style, Part::Rows);
    let weight = rows
        .iter()
        .find(|g| g.role == Some(Role::Row) && g.label == labels::WEIGHT.0)
        .expect("row text weight control");
    assert_eq!(weight.options.iter().filter(|o| o.selected).count(), 1);
}

#[test]
fn growing_sheet_can_shorten_the_font_list() {
    let height = |window, button_y| {
        let (sheet, _, _) = sheet_layout(window, 1.);
        font_popup_height(button_y - 8., sheet - button_y - 40., true) - 80.
    };
    let old = height(800., 268.);
    let short = height(900., 230.);
    assert!(short < old);
    assert_eq!(font_reveal(old, short, Some(12)), Some(12));
    assert_eq!(font_reveal(short, short, Some(12)), None);
    assert_eq!(font_reveal(short, old, Some(12)), None);
    assert_eq!(font_reveal(old, short, None), None);
}

#[test]
fn dark_shades_share_the_header_and_composite_over_the_preview() {
    let theme = Theme {
        dark: true,
        contrast: false,
    };
    for (i, header, color) in [
        (1, Header::Tint, 0x343c48),
        (2, Header::Deep, 0x424b5a),
        (3, Header::Solid, 0x586889),
    ] {
        assert_eq!(
            shade_sample(theme, header, GroupId::HeadFill, i),
            Some(color)
        );
        assert_eq!(shade_sample(theme, header, GroupId::Accent, 2), Some(color));
    }
    for (label, index, alpha) in [
        (GroupId::Accent, 1, 0.07),
        (GroupId::LineShade, 0, 0.26),
        (GroupId::LineShade, 1, 0.58),
        (GroupId::FillShade, 0, 0.05),
        (GroupId::FillShade, 1, 0.10),
    ] {
        assert_eq!(
            shade_sample(theme, Header::Solid, label, index),
            Some(theme.slate(alpha).over(0x232a35))
        );
    }
}

#[test]
fn popup_leaves_a_partial_row_without_covering_the_trigger() {
    for (above, below, weights, expected) in [
        (100., 500., true, 360.),
        (420., 100., false, 360.),
        (100., 272., true, 264.),
        (236., 100., false, 228.),
    ] {
        let height = font_popup_height(above, below, weights);
        assert_eq!(height, expected);
        let rows = height - if weights { 80. } else { 44. };
        assert!(rows >= 64. && rows % 32. > 0.);
    }
}

#[test]
fn closing_retraces_only_the_visible_part_of_entry() {
    for reduced in [true, false] {
        let duration = if reduced { 0.16 } else { 0.44 };
        let shown = stage_phase(duration / 4., reduced, None);
        assert_eq!(shown, 0.25);
        assert_eq!(stage_phase(0., reduced, Some(shown)), shown);
        assert_eq!(stage_phase(duration / 8., reduced, Some(shown)), 0.125);
        assert_eq!(stage_phase(duration / 4., reduced, Some(shown)), 0.);
        assert_eq!(stage_phase(duration, reduced, Some(shown)), 0.);
    }
}

#[test]
fn installed_face_beyond_the_first_page_remains_selected_after_search() {
    let names: Vec<_> = (1..=81).map(|i| format!("Family {i}")).collect();
    let plain = Preset::Plain.style();
    for (part, role) in [(Part::Table, None), (Part::Rows, Some(Role::Number))] {
        let search = font_entries(&plain, part, role, &names, "Family 81");
        let applied = submitted_font(&search, "Family 81")
            .expect("selected family beyond the initial font list");
        let reopened = font_entries(&applied, part, role, &names, "");
        assert_eq!(
            reopened
                .iter()
                .filter(|e| matches!(e.family, Some(Font::Family(_))))
                .count(),
            80
        );
        let selected: Vec<_> = reopened
            .iter()
            .filter(|e| e.selected)
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(selected, ["Family 81"]);
        assert!(font_entries(&applied, part, role, &names, "missing").is_empty());
    }
}

#[test]
fn narrow_grid_ends_at_the_visible_sheet_during_travel() {
    assert_eq!(sheet_layout(660., 1.), (356., 8., 296.));
    for height in [660., 661., 733.] {
        for travel in [0., 0.25, 0.5, 0.75, 1.] {
            let (sheet, bottom, grid) = sheet_layout(height, travel);
            assert_eq!(grid, (height - bottom - sheet).min(height));
        }
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("pell-styles-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                result => result.expect("new disposable root"),
            }
            return Self(dir.canonicalize().expect("absolute path"));
        }
    }
    fn root(&self) -> PathBuf {
        self.0.join("private")
    }
    fn file(&self, name: &str, format: Builtin) -> Target {
        Target::file(&self.0.join(name), format).expect("absolute")
    }
    fn open(&self) -> Book {
        Book::load(&self.root()).expect("read")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("cleanup");
    }
}
fn show(book: &Book, target: &Target) -> Panel {
    book.panel(target.clone(), 0).expect("panel")
}
fn apply(book: &mut Book, target: &Target, intent: Intent) -> Panel {
    book.apply(&show(book, target), intent).expect("publish");
    show(book, target)
}
fn pick(name: &str) -> Intent {
    Intent::Pick(Reference::BuiltIn(key(name)))
}

#[test]
fn latest_pick_survives_panel_close_while_initial_write_is_pending() {
    for replaced in [false, true] {
        let dir = Scratch::new();
        let target = dir.file("rapid.csv", CSV);
        let owner = (OpenId::new(), target.clone());
        let mut book = dir.open();
        let panel = show(&book, &target);
        let Offer::Start(Some(task)) = panel.offer(&pick("grid"), false, None) else {
            panic!("first pick")
        };
        let mut write = Publication::start(owner.clone(), 1);
        let window = task.clone();
        for next in ["card", "bold"] {
            assert!(matches!(
                panel.offer(&pick(next), true, Some(&window)),
                Offer::Queued
            ));
        }
        drop(window);
        write.defer_close();
        let first = book.apply(&panel, pick("grid"));
        let last = task.next_after(&first).expect("pending choice");
        assert_eq!(show(&dir.open(), &target).style, Preset::Grid.style());
        let result = book.apply(&show(&book, &target), Intent::Pick(last));
        assert!(task.next_after(&result).is_none());
        let session = if replaced { 2 } else { 1 };
        assert_eq!(
            write.finish(&mut book, Some(&owner), session, false, result.is_ok()),
            (!replaced, Outcome::Close)
        );
        assert_eq!(show(&dir.open(), &target).style, Preset::Bold.style());
        assert_eq!(show(&book, &target).can_undo, !replaced);
        if !replaced {
            assert_eq!(
                apply(&mut book, &target, Intent::Undo).style,
                Preset::Grid.style()
            );
        }
    }
}

#[test]
fn preview_precedes_publication_and_reverts_to_last_success_after_conflict() {
    let dir = Scratch::new();
    let target = dir.file("preview.csv", CSV);
    let mut book = dir.open();
    let initial = show(&book, &target);
    let mut preview = initial.clone();
    preview.preview_change(&pick("grid"));
    assert_eq!(preview.style, Preset::Grid.style());
    assert_eq!(preview.tiles.iter().filter(|t| t.selected).count(), 1);
    assert_eq!(show(&book, &target).style, initial.style);
    preview.preview_change(&pick("card"));
    assert_eq!(preview.style, Preset::Card.style());
    book.apply(&initial, pick("grid")).expect("first save");
    let committed = show(&book, &target);
    apply(&mut dir.open(), &target, pick("striped"));
    assert_eq!(book.apply(&committed, pick("card")), Err(Error::Stale));
    assert_eq!(show(&book, &target).style, Preset::Grid.style());
    assert_eq!(show(&dir.open(), &target).style, Preset::Striped.style());
}

#[test]
fn file_type_all_and_restart() {
    let dir = Scratch::new();
    let a = dir.file("private name.csv", CSV);
    let b = dir.file("b.csv", CSV);
    let t = dir.file("c.tsv", TSV);
    let mut book = dir.open();
    let initial = show(&book, &a);
    assert_eq!(initial.tiles.len(), 15);
    assert_eq!(initial.style, Preset::Plain.style());
    assert_eq!(
        book.apply(&initial, Intent::Save("No changes".into())),
        Err(Error::Invalid)
    );
    assert!(!dir.root().exists());
    apply(&mut book, &a, pick("grid"));
    apply(&mut book, &a, Intent::All);
    apply(&mut book, &a, pick("striped"));
    apply(&mut book, &a, Intent::Type);
    apply(&mut book, &a, pick("card"));
    let mut book = dir.open();
    assert_eq!(show(&book, &a).style, Preset::Card.style());
    assert_eq!(show(&book, &b).style, Preset::Striped.style());
    assert_eq!(show(&book, &t).style, Preset::Grid.style());
    assert!(apply(&mut book, &a, pick("striped")).scope == Level::Type);
    apply(&mut book, &t, pick("heat"));
    apply(&mut book, &t, Intent::Type);
    apply(&mut book, &a, pick("bars"));
    apply(&mut book, &a, Intent::All);
    assert!(show(&book, &a).scope == Level::All);
    assert_eq!(show(&book, &b).style, Preset::Bars.style());
    assert_eq!(show(&book, &t).style, Preset::Heat.style());
    assert!(
        !fs::read_to_string(dir.root().join("styles"))
            .expect("library")
            .contains("private name")
    );
}

#[test]
fn edited_steps_and_shared_appearances() {
    let dir = Scratch::new();
    let a = dir.file("a.csv", CSV);
    let b = dir.file("b.csv", CSV);
    let mut book = dir.open();
    let initial = show(&book, &a);
    let mut style = initial.style.clone();
    for size in [14, 15, 16] {
        style.row.size = size;
        assert!(
            apply(
                &mut book,
                &a,
                Intent::Edit(Box::new(style.clone()), Some(initial.revision))
            )
            .edited
        );
    }
    assert_eq!(apply(&mut book, &a, Intent::Undo).style, initial.style);
    apply(&mut book, &a, Intent::Edit(Box::new(style.clone()), None));
    assert!(!apply(&mut book, &a, Intent::Edit(Box::new(initial.style), None)).edited);
    apply(&mut book, &a, Intent::Edit(Box::new(style.clone()), None));
    let saved = apply(&mut book, &a, Intent::Save("Måne".into()));
    let Some(Reference::Custom(id)) = saved.base else {
        panic!("custom")
    };
    apply(&mut book, &b, Intent::Pick(Reference::Custom(id)));
    apply(&mut book, &a, Intent::Rename(id, "Night".into()));
    assert_eq!(show(&book, &b).name, "Night");
    style.total.ink = Some(Ink::Green);
    apply(&mut book, &a, Intent::Edit(Box::new(style.clone()), None));
    apply(&mut book, &a, Intent::Update);
    assert_eq!(show(&book, &b).style, style);
    let copy = apply(
        &mut book,
        &a,
        Intent::Duplicate(Reference::Custom(id), "Copy".into()),
    );
    assert_eq!(copy.tiles.len(), 17);
    apply(&mut book, &a, Intent::Delete(id));
    let book = dir.open();
    for target in [a, b] {
        let panel = show(&book, &target);
        assert!(panel.edited && panel.base.is_none());
        assert_eq!(panel.style, style);
    }
}

#[test]
fn stale_and_unavailable_never_replace() {
    let dir = Scratch::new();
    let a = dir.file("a.csv", CSV);
    let mut book = dir.open();
    let mut stale = dir.open();
    let first = show(&book, &a);
    apply(&mut book, &a, pick("card"));
    assert_eq!(book.apply(&first, pick("grid")), Err(Error::Stale));
    assert!(stale.apply(&show(&stale, &a), pick("grid")).is_err());
    assert_eq!(show(&dir.open(), &a).style, Preset::Card.style());
    fs::write(dir.root().join("styles"), "damaged").expect("damage");
    assert!(Book::load(&dir.root()).is_err());
    assert_eq!(
        fs::read(dir.root().join("styles")).expect("read"),
        b"damaged"
    );
}

#[cfg(unix)]
#[test]
fn identity_is_non_lossy_and_linked_root_is_rejected() {
    use std::{
        ffi::OsStr,
        os::unix::{ffi::OsStrExt, fs::symlink},
    };
    let dir = Scratch::new();
    let target = |byte, format| Target::file(&dir.0.join(OsStr::from_bytes(&[byte])), format);
    assert!(target(0xff, CSV) != target(0xfe, CSV));
    assert!(target(0xff, CSV) != target(0xff, TSV));
    assert!(target(0xff, CSV) == target(0xff, CSV));
    symlink(&dir.0, dir.root()).expect("link");
    assert!(Book::load(&dir.root()).is_err());
}

#[test]
fn layer_choices_keep_links_and_recover_dependencies() {
    let mut s = Preset::Plain.style();
    for p in Preset::ALL {
        for (part, _) in Part::ALL {
            for group in groups(&p.style(), part) {
                for choice in group.options {
                    assert_eq!(
                        decode(&encode(&choice.style).expect("encode")).expect("decode"),
                        choice.style
                    );
                }
            }
        }
    }
    let change = |s: &Style, part, label, option: &str| {
        groups(s, part)
            .into_iter()
            .find(|g| g.label == label)
            .expect("group")
            .options
            .into_iter()
            .find(|o| o.label == option)
            .expect("choice")
            .style
    };
    s = change(&s, Part::Lines, labels::PATTERN.0, "Dotted");
    assert_eq!(s.visible().pattern, Some(Pattern::Dotted));
    s = change(&s, Part::Pinned, labels::INK.0, "Green");
    assert_eq!(s.pinned.ink, Some(Ink::Green));
    s = change(&s, Part::Pinned, labels::INK.0, labels::LINK);
    s.head.ink = Ink::Gold;
    assert_eq!(s.pinned.resolve(&s.head).ink, Ink::Gold);
}

#[test]
fn undo_is_bound_to_the_open_panel_even_for_a_late_publication() {
    let dir = Scratch::new();
    let a = dir.file("a.csv", CSV);
    let b = dir.file("b.csv", CSV);
    let mut book = dir.open();
    let old = apply(&mut book, &a, pick("card"));
    assert!(old.can_undo);
    let other = show(&book, &b);
    assert!(!other.can_undo);
    assert_eq!(book.apply(&other, Intent::Undo), Err(Error::Stale));
    // The writer returns after the panel has been dismissed and reopened.
    book.end_session();
    assert_eq!(book.apply(&old, Intent::Undo), Err(Error::Stale));
    assert!(!show(&book, &a).can_undo);
    assert_eq!(show(&book, &a).style, Preset::Card.style());
    apply(&mut book, &b, pick("grid"));
    assert!(!apply(&mut book, &b, Intent::Undo).can_undo);
    assert_eq!(show(&book, &a).style, Preset::Card.style());
}

#[test]
fn spacing_interleaves_with_grouped_steps_without_a_disk_write() {
    let dir = Scratch::new();
    let a = dir.file("a.csv", CSV);
    let mut book = dir.open();
    book.spacing(&show(&book, &a), false, true, false)
        .expect("compact");
    assert!(!dir.root().exists());
    let first = show(&book, &a);
    for size in [14, 15, 16] {
        let mut style = first.style.clone();
        style.number.size = Some(size);
        apply(
            &mut book,
            &a,
            Intent::Edit(Box::new(style), Some(first.revision)),
        );
    }
    let edited = show(&book, &a);
    book.spacing(&edited, true, false, false).expect("normal");
    let last = show(&book, &a);
    assert_eq!(last.undo_spacing, Some(true));
    assert!(book.apply(&last, Intent::Undo).is_err());
    book.spacing(&last, false, true, true).expect("undo normal");
    assert_eq!(show(&book, &a).style.number.size, Some(16));
    let before = apply(&mut book, &a, Intent::Undo);
    assert_eq!(before.style, first.style);
    assert_eq!(before.undo_spacing, Some(false));
    book.spacing(&before, true, false, true)
        .expect("undo compact");
    assert!(!show(&book, &a).can_undo);
}

#[test]
fn row_choices_identify_their_text_role_before_edits() {
    let rows = groups(&Preset::Plain.style(), Part::Rows);
    let names = rows
        .iter()
        .filter(|g| g.label == labels::SIZE)
        .map(|g| labels::choice(g.role, g.label, &g.options[2].label))
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        ["Text, Size, Increase size", "Numbers, Size, Increase size"]
    );
    for group in rows
        .iter()
        .filter(|g| g.label == labels::MARKS.0 || g.label == labels::PLACES.0)
    {
        assert_eq!(group.role, Some(Role::Number));
    }
}

#[test]
fn repeated_size_steps_use_current_values_and_stop_at_bounds() {
    let plain = Preset::Plain.style();
    for role in [
        Role::Row,
        Role::Number,
        Role::Total,
        Role::Header,
        Role::Pinned,
    ] {
        let mut current = plain.clone();
        for n in resolved(&plain, role).size + 1..=18 {
            current = size_step(&current, role, 1).expect("size step below the maximum");
            assert_eq!(resolved(&current, role).size, n);
        }
        assert!(size_step(&current, role, 1).is_none());
        let smallest = size_step(&current, role, i8::MIN).expect("step to minimum size");
        assert_eq!(resolved(&smallest, role).size, 10);
        assert!(size_step(&smallest, role, -1).is_none());
        assert_eq!(size_step(&smallest, role, i8::MAX), Some(current));
        if matches!(role, Role::Number | Role::Total | Role::Pinned) {
            assert_eq!(size_step(&smallest, role, 0), Some(plain.clone()));
        }
    }
    assert_eq!(
        decimal_step(&plain, 2, i8::MIN)
            .expect("step to minimum decimals")
            .places,
        Places::Zero
    );
    assert_eq!(
        decimal_step(&plain, 2, i8::MAX)
            .expect("step to maximum decimals")
            .places,
        Places::ALL[5]
    );
}

#[test]
fn size_limits_preserve_parent_links() {
    for (limit, blocked, available) in [(10, 0, 2), (18, 2, 0)] {
        let mut style = Preset::Plain.style();
        style.head.size = limit;
        style.row.size = limit;
        for (part, role) in [
            (Part::Rows, Role::Number),
            (Part::Pinned, Role::Pinned),
            (Part::Total, Role::Total),
        ] {
            let size = groups(&style, part)
                .into_iter()
                .find(|g| g.step == Some(Step::Size(role)))
                .expect("size stepper");
            let clamped = &size.options[blocked];
            assert!(!clamped.enabled && !clamped.selected);
            assert_eq!(clamped.style, style);
            assert!(size.options[available].enabled);
            assert_ne!(size.options[available].style, style);
        }
    }
}

#[test]
fn inheritance_and_reset_can_be_undone_after_their_controls_disappear() {
    let dir = Scratch::new();
    let target = dir.file("a.csv", CSV);
    let mut book = dir.open();
    apply(&mut book, &target, pick("grid"));
    book.end_session();
    let inherited = apply(&mut book, &target, Intent::Inherit);
    assert!(inherited.scope == Level::Plain && inherited.can_undo);
    let restored = apply(&mut book, &target, Intent::Undo);
    assert_eq!(restored.style, Preset::Grid.style());
    assert!(!restored.can_undo);
    let mut edit = restored.style;
    edit.row.size = 18;
    apply(
        &mut book,
        &target,
        Intent::Edit(Box::new(edit.clone()), None),
    );
    assert!(!apply(&mut book, &target, Intent::Reset).edited);
    assert_eq!(apply(&mut book, &target, Intent::Undo).style, edit);
}

#[test]
fn displayed_size_relinks_only_size_even_at_the_limits() {
    for (part, role) in [
        (Part::Rows, Role::Number),
        (Part::Pinned, Role::Pinned),
        (Part::Total, Role::Total),
    ] {
        let center = |style: &Style| {
            groups(style, part)
                .into_iter()
                .find(|group| group.step == Some(Step::Size(role)))
                .expect("size stepper")
                .options[1]
                .style
                .clone()
        };
        for size in [10, 14, 18] {
            let mut linked = Preset::Plain.style();
            linked.head.size = size;
            linked.row.size = size;
            toggle(&mut linked, role, Toggle::Italic);
            assert_eq!(center(&linked), linked);
            for local in [10, 14, 18] {
                let mut overridden = linked.clone();
                let text = match role {
                    Role::Number => &mut overridden.number,
                    Role::Pinned => &mut overridden.pinned,
                    Role::Total => &mut overridden.total,
                    _ => unreachable!(),
                };
                text.size = Some(local);
                assert_eq!(center(&overridden), linked);
            }
        }
    }
}

#[test]
fn deferred_reload_survives_dismissal_failure_and_switch_without_repeating_the_alert() {
    let dir = Scratch::new();
    let mut failures = PendingFailures::default();
    let a = dir.file("a.csv", CSV);
    let b = dir.file("b.csv", CSV);
    failures.record(a.clone(), Failure::Stale);
    failures.record(a.clone(), Failure::Reopen);
    assert!(failures.needs_reload(&a));
    assert_eq!(failures.take(&a), None);
    // The panel closes before its worker reports failure.
    assert!(!failures.needs_reload(&b));
    assert!(!failures.finish_reload(&a, false));
    assert!(!failures.finish_reload(&b, true));
    for i in 0..PendingFailures::LIMIT {
        failures.record(
            dir.file(&format!("other-{i}.csv"), CSV),
            Failure::Unavailable,
        );
    }
    assert!(failures.needs_reload(&a));
    assert_eq!(failures.take(&a), None);
    assert!(failures.finish_reload(&a, true));
    assert!(!failures.needs_reload(&a));
    assert!(!failures.finish_reload(&a, true));
    assert_eq!(failures.take(&a), None);
}

#[test]
fn late_failure_follows_only_its_file_and_is_consumed_once() {
    let dir = Scratch::new();
    let mut failures = PendingFailures::default();
    let a = dir.file("a.csv", CSV);
    failures.record(a.clone(), Failure::NameTaken);
    failures.record(a.clone(), Failure::Stale);
    assert_eq!(failures.take(&dir.file("b.csv", CSV)), None);
    assert_eq!(failures.take(&dir.file("a.csv", TSV)), None);
    assert_eq!(failures.take(&dir.file("a.csv", CSV)), Some(Failure::Stale));
    assert_eq!(failures.take(&a), None);
    failures.record(a.clone(), Failure::Unavailable);
    for i in 0..PendingFailures::LIMIT {
        failures.record(dir.file(&format!("{i}.csv"), CSV), Failure::Unavailable);
    }
    assert_eq!(failures.take(&a), None);
    assert_eq!(
        failures.take(&dir.file("0.csv", CSV)),
        Some(Failure::Unavailable)
    );
}

#[test]
fn formatting_from_footer_remembers_the_last_focused_text_editor() {
    let mut focus = TextFocus::default();
    let mut style = Preset::Plain.style();
    let row = style.row.clone();
    assert_eq!(focus.target(Part::Rows), Some(Role::Row));
    focus.visit(Some(Role::Number));
    focus.visit(None);
    toggle(
        &mut style,
        focus.target(Part::Rows).expect("editor"),
        Toggle::Bold,
    );
    assert_eq!(style.row, row);
    assert_eq!(style.number.weight, Some(Weight::Bold));
    focus.visit(Some(Role::Row));
    focus.visit(None);
    assert_eq!(focus.target(Part::Rows), Some(Role::Row));
    assert_eq!(focus.target(Part::Header), Some(Role::Header));
    assert_eq!(focus.target(Part::Styles), None);
}

#[test]
fn detached_discard_is_local_until_explicit_inheritance() {
    for level in [Level::File, Level::Type, Level::All] {
        let dir = Scratch::new();
        let a = dir.file("a.csv", CSV);
        let b = dir.file("b.csv", if level == Level::All { TSV } else { CSV });
        let mut book = dir.open();
        if level == Level::File {
            apply(&mut book, &a, pick("grid"));
            apply(&mut book, &a, Intent::Type);
        }
        let style = Preset::Card.style();
        apply(&mut book, &a, Intent::Edit(Box::new(style.clone()), None));
        let Some(Reference::Custom(id)) = apply(&mut book, &a, Intent::Save("Mine".into())).base
        else {
            panic!("custom")
        };
        if level != Level::File {
            apply(
                &mut book,
                &a,
                if level == Level::Type {
                    Intent::Type
                } else {
                    Intent::All
                },
            );
        }
        apply(&mut book, &a, Intent::Delete(id));
        let other = if level == Level::File {
            Preset::Grid.style()
        } else {
            style.clone()
        };
        let mut book = dir.open();
        let discarded = apply(&mut book, &a, Intent::Reset);
        assert!(discarded.scope == Level::File && !discarded.edited);
        assert_eq!(discarded.style, Preset::Plain.style());
        assert_eq!(show(&book, &b).style, other);
        let restored = apply(&mut book, &a, Intent::Undo);
        assert!(restored.scope == level && restored.edited && restored.base.is_none());
        assert_eq!(restored.style, style);
        apply(&mut book, &a, Intent::Reset);
        let mut book = dir.open();
        assert_eq!(show(&book, &a).style, Preset::Plain.style());
        assert_eq!(show(&book, &b).style, other);
        let inherited = apply(&mut book, &a, Intent::Inherit);
        assert_eq!(inherited.style, other);
        assert!(inherited.scope == show(&book, &b).scope);
        apply(&mut book, &a, Intent::Inherit);
        assert!(show(&book, &b).scope == Level::Plain);
        apply(&mut book, &a, Intent::Undo);
        assert_eq!(show(&book, &b).style, other);
    }
}

#[test]
fn detached_steps_to_plain_group_and_resume_inheritance() {
    for level in [Level::File, Level::Type, Level::All] {
        let dir = Scratch::new();
        let a = dir.file("a.csv", CSV);
        let b = dir.file("b.csv", if level == Level::All { TSV } else { CSV });
        let mut book = dir.open();
        let plain = Preset::Plain.style();
        let mut saved = plain.clone();
        saved.row.size = 14;
        apply(&mut book, &a, Intent::Edit(Box::new(saved.clone()), None));
        let Some(Reference::Custom(id)) = apply(&mut book, &a, Intent::Save("Mine".into())).base
        else {
            panic!("custom")
        };
        match level {
            Level::Type => {
                apply(&mut book, &a, Intent::Type);
            }
            Level::All => {
                apply(&mut book, &a, Intent::All);
            }
            _ => {}
        }
        apply(&mut book, &a, Intent::Delete(id));
        let mut book = dir.open();
        let run = Some(show(&book, &a).revision);
        let mut smaller = plain.clone();
        smaller.row.size = 12;
        let edited = apply(&mut book, &a, Intent::Edit(Box::new(smaller), run));
        assert!(edited.edited && edited.base.is_none());
        let reverted = apply(&mut book, &a, Intent::Edit(Box::new(plain.clone()), run));
        assert!(!reverted.edited);
        let restored = apply(&mut book, &a, Intent::Undo);
        assert!(restored.edited && restored.base.is_none() && !restored.can_undo);
        assert_eq!(restored.style, saved);
        apply(&mut book, &a, Intent::Edit(Box::new(plain.clone()), None));
        let mut book = dir.open();
        let current = show(&book, &a);
        assert!(!current.edited);
        assert_eq!(current.style, plain);
        if level == Level::File {
            assert!(current.scope == Level::Plain);
            apply(&mut book, &b, pick("grid"));
            apply(&mut book, &b, Intent::Type);
            assert_eq!(show(&dir.open(), &a).style, Preset::Grid.style());
        } else {
            assert!(current.scope == Level::File);
            let other = show(&book, &b);
            assert!(other.scope == level && other.edited && other.base.is_none());
            assert_eq!(other.style, saved);
        }
    }
}

#[test]
fn numbered_duplicates_leave_the_file_and_advance_across_pages() {
    let dir = Scratch::new();
    let target = dir.file("demo.csv", CSV);
    let mut book = dir.open();
    let grid = apply(&mut book, &target, pick("grid"));
    for n in 2..=PAGE + 2 {
        let name = book.duplicate_name(&target, if n == 2 { "Plain" } else { "Plain 2" });
        assert_eq!(name, format!("Plain {n}"));
        let current = apply(
            &mut book,
            &target,
            Intent::Duplicate(Reference::BuiltIn(key("plain")), name.clone()),
        );
        assert_eq!(current.style, grid.style);
        let page = book.saved_tile(&target, &name).expect("copy").1;
        assert_eq!(page, (n - 2) / PAGE);
        assert!(
            book.panel(target.clone(), page)
                .expect("copy page")
                .tiles
                .iter()
                .any(|t| t.name == name && !t.selected)
        );
    }
    assert_eq!(show(&dir.open(), &target).style, grid.style);
    let last = book
        .panel(target.clone(), 1)
        .expect("second gallery page")
        .tiles[0]
        .id
        .reference()
        .cloned()
        .expect("saved style on the second page");
    apply(&mut book, &target, Intent::Pick(last.clone()));
    let reopened = dir.open();
    let page = reopened.selected_page(&target);
    assert_eq!(page, 1);
    let panel = reopened
        .panel(target, page)
        .expect("selected page after reopening");
    assert!(
        panel
            .tiles
            .iter()
            .any(|tile| tile.selected && tile.id.reference() == Some(&last))
    );
}

#[test]
fn set_resets_keep_independent_text_and_hidden_dependencies() {
    let original = Preset::Plain.style();
    let mut s = original.clone();
    s.number.size = Some(s.row.size);
    s.row.italic = true;
    s.apply(crate::table_style::Change::FillShade(Shade::Clear));
    assert!(changed(&s, &original, Part::Rows));
    let s = reset_set(&s, &original, Part::Rows, GroupId::Numbers).expect("override");
    assert_eq!(s.number, original.number);
    assert!(s.row.italic);
    assert_eq!(s.fill, Fill::Alternate);
    let s = reset_set(&s, &original, Part::Rows, GroupId::FillShade).expect("shade");
    assert_eq!(s.fill, Fill::Alternate);
    assert_eq!(s.fill_shade, original.fill_shade);
    assert!(reset_set(&s, &original, Part::Header, GroupId::Text).is_none());
}
#[test]
fn automatic_places_step_from_detected_precision_and_return_to_auto() {
    let s = Preset::Plain.style();
    assert!(decimal_step(&s, 4, 1).is_none());
    assert!(decimal_step(&s, 0, -1).is_none());
    let two = decimal_step(&s, 1, 1).expect("two");
    assert_eq!(two.places, Places::Two);
    assert_eq!(decimal_step(&two, 4, -1).expect("one").places, Places::One);
    assert_eq!(decimal_step(&two, 4, 0).expect("auto"), s);
}

#[test]
fn independent_regular_text_is_not_dimmed_with_linked_numbers() {
    let mut style = Preset::Plain.style();
    for role in [Role::Row, Role::Number] {
        let groups = groups(&style, Part::Rows);
        let switches = groups
            .iter()
            .find(|g| g.label == labels::STYLE && g.role == Some(role))
            .expect("switches");
        assert!(!switches.inactive());
        assert_eq!(switches.follows_parent(), role == Role::Number);
    }
    style.number.italic = Some(false);
    let groups = groups(&style, Part::Rows);
    let switches = groups
        .iter()
        .find(|g| g.label == labels::STYLE && g.role == Some(Role::Number))
        .expect("overridden");
    assert!(!switches.inactive() && !switches.follows_parent());
    assert!(
        groups
            .iter()
            .any(|g| g.label == labels::FILL_SHADE.0 && g.inactive())
    );
}

#[test]
fn repeated_translations_do_not_define_choice_or_reset_identity() {
    let base = Style::default();
    let mut edited = base.clone();
    edited.fill = Fill::All;
    let mut rows = groups(&edited, Part::Rows);
    for group in &mut rows {
        group.label = "Same";
        for option in &mut group.options {
            option.label = "Same".into();
        }
    }
    let fill = rows.iter().find(|g| g.id == GroupId::Fill).expect("fill");
    let reset = reset_set(&edited, &base, Part::Rows, fill.id).expect("local reset");
    assert_eq!(reset.fill, base.fill);
    let linked = rows
        .iter()
        .find(|g| g.role == Some(Role::Number) && g.id == GroupId::Font)
        .expect("font");
    assert!(linked.follows_parent());
    for (i, option) in linked.options.iter().enumerate() {
        assert!(
            linked.options[..i]
                .iter()
                .all(|other| other.id != option.id)
        );
    }
}

#[test]
fn same_named_installed_and_builtin_faces_require_a_choice() {
    let entries = font_entries(
        &Style::default(),
        Part::Rows,
        Some(Role::Row),
        &["Serif".into()],
        "Serif",
    );
    assert_eq!(entries.len(), 2);
    assert!(submitted_font(&entries, "Serif").is_none());
}

#[test]
fn panel_order_and_legacy_keys_are_independent_of_gallery_order() {
    use TileGroup::*;
    let dir = Scratch::new();
    let panel = show(&dir.open(), &dir.file("a.csv", CSV));
    let expected = [
        ("plain", Preset::Plain, Simple),
        ("quiet", Preset::Quiet, Simple),
        ("card", Preset::Card, Simple),
        ("academic", Preset::Academic, Lines),
        ("index", Preset::Index, Lines),
        ("grid", Preset::Grid, Lines),
        ("squares", Preset::Squares, Lines),
        ("editorial", Preset::Editorial, Lines),
        ("ledger", Preset::Ledger, Lines),
        ("striped", Preset::Striped, Filled),
        ("strips", Preset::Strips, Filled),
        ("columns", Preset::Columns, Filled),
        ("bold", Preset::Bold, Filled),
        ("bars", Preset::Bars, Filled),
        ("heat", Preset::Heat, Filled),
    ];
    assert_eq!(panel.tiles.len(), expected.len());
    for p in Preset::ALL {
        assert_eq!(
            expected
                .iter()
                .filter(|(_, variant, _)| *variant == p)
                .count(),
            1
        );
    }
    for (tile, (name, variant, group)) in panel.tiles.iter().zip(expected) {
        let k = key(name);
        let p = preset(&k).expect("legacy key");
        assert_eq!(p, variant);
        assert!(tile.id == TileId::Style(Reference::BuiltIn(k)));
        assert_eq!(tile.group, group);
        assert_eq!(tile.name, p.name());
        assert_eq!(tile.style, p.style());
    }
}

#[test]
fn tile_commands_follow_identity_across_reorder_and_reject_retired_choices() {
    use TileCommand::*;
    let dir = Scratch::new();
    let file = dir.file("choices.csv", CSV);
    let mut book = dir.open();
    let edited = apply(
        &mut book,
        &file,
        Intent::Edit(Box::new(Preset::Grid.style()), None),
    );
    assert_eq!(edited.tile_commands(&TileId::Edited), [Edit, New, Discard]);
    let mut panel = apply(&mut book, &file, Intent::Save("Mine".into()));
    let Some(Reference::Custom(id)) = panel.base else {
        panic!("saved")
    };
    let custom = TileId::Style(Reference::Custom(id));
    let builtin = TileId::Style(Reference::BuiltIn(key("plain")));
    assert_eq!(panel.tile_commands(&builtin), [Edit, Duplicate]);
    assert!(panel.tile_action(&builtin, Delete).is_none());
    assert!(panel.tile_action(&TileId::Edited, Discard).is_none());
    for tile in &mut panel.tiles {
        tile.name = "Same".into();
    }
    panel.tiles.reverse();
    assert_eq!(
        panel.tile_commands(&custom),
        [Edit, Rename, Duplicate, Delete]
    );
    let Some(TileAction::Apply(Intent::Delete(bound))) = panel.tile_action(&custom, Delete) else {
        panic!("delete")
    };
    assert!(bound == id);
    let changed = apply(
        &mut book,
        &file,
        Intent::Edit(Box::new(Preset::Card.style()), None),
    );
    assert_eq!(
        changed.tile_commands(&TileId::Edited),
        [Edit, Save, New, Discard]
    );
    assert_eq!(book.apply(&panel, Intent::Delete(bound)), Err(Error::Stale));
    let after = apply(&mut book, &file, Intent::Delete(id));
    assert!(after.tile_action(&custom, Delete).is_none());
    assert!(after.tile_action(&TileId::Edited, Save).is_none());
}

#[test]
fn discard_retires_edited_before_delayed_success_or_rollback() {
    for conflict in [false, true] {
        let dir = Scratch::new();
        let file = dir.file("discard.csv", CSV);
        let mut book = dir.open();
        let original = apply(
            &mut book,
            &file,
            Intent::Edit(Box::new(Preset::Grid.style()), None),
        );
        let Some(TileAction::Apply(intent)) =
            original.tile_action(&TileId::Edited, TileCommand::Discard)
        else {
            panic!("discard")
        };
        let mut preview = original.clone();
        preview.preview_change(&intent);
        assert!(preview.tile_commands(&TileId::Edited).is_empty());
        assert_eq!(preview.style, Preset::Plain.style());
        if conflict {
            apply(&mut dir.open(), &file, pick("card"));
        }
        let result = book.apply(&original, intent);
        assert_eq!(result, if conflict { Err(Error::Stale) } else { Ok(()) });
        let returned = show(&book, &file);
        assert_eq!(returned.edited, conflict);
        assert_eq!(
            returned.style,
            if conflict {
                original.style
            } else {
                preview.style
            }
        );
    }
}
