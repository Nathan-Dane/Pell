use pell_actions::styles::{Change::*, *};
use std::{fmt::Write, fs};

fn key(s: &str) -> Key {
    Key::new(s).expect("token")
}
fn target(file: u128, kind: &str) -> Target {
    Target {
        family: key("table"),
        file,
        kind: key(kind),
        fallback: key("plain"),
    }
}
fn value(n: u8) -> Value {
    Value::new(2, &[0, n, 255]).expect("appearance")
}
fn builtin(s: &str) -> Reference {
    Reference::BuiltIn(key(s))
}
fn edit(n: u8) -> Change {
    Edit {
        value: value(n),
        builtin: Some(value(0)),
        run: None,
    }
}
fn apply(lib: &mut Library, t: &Target, c: Change) -> Option<StyleId> {
    lib.change(lib.revision(), t, c).expect("write")
}
fn load(dir: &tempfile::TempDir) -> Library {
    Library::load(&dir.path().canonicalize().expect("private root")).expect("load")
}
fn selected(lib: &Library, t: &Target, r: Reference) {
    assert!(lib.effective(t).choice == Choice::Use(r));
}
fn saved(lib: &mut Library, t: &Target) -> StyleId {
    apply(lib, t, edit(1));
    apply(
        lib,
        t,
        SaveAs {
            name: "Blå sky".into(),
        },
    )
    .expect("id")
}

#[test]
fn promotion_clears_only_the_current_narrower_choices() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let csv = target(1, "csv");
    let notes = target(2, "notes");
    let other = target(3, "csv");
    for t in [&notes, &csv] {
        apply(&mut lib, t, Pick(builtin(t.kind.as_str())));
        apply(&mut lib, t, SetDefault(DefaultScope::Type));
        assert!(lib.choice(&t.family, &Scope::File(t.file)).is_none());
    }
    apply(&mut lib, &other, Pick(builtin("specific")));
    apply(&mut lib, &csv, Pick(builtin("specific")));
    apply(&mut lib, &csv, Pick(builtin("csv")));
    assert!(lib.choice(&csv.family, &Scope::File(1)).is_none());
    let fourth = target(4, "csv");
    apply(&mut lib, &fourth, Pick(builtin("new")));
    apply(&mut lib, &fourth, SetDefault(DefaultScope::All));
    let mut lib = load(&dir);
    for t in [&fourth, &csv, &target(5, "tsv")] {
        selected(&lib, t, builtin("new"));
        assert!(lib.effective(t).scope == Some(Scope::All));
    }
    selected(&lib, &other, builtin("specific"));
    selected(&lib, &notes, builtin("notes"));
    let separate = Target {
        family: key("other"),
        ..csv.clone()
    };
    selected(&lib, &separate, builtin("plain"));
    apply(&mut lib, &csv, Reset(Scope::All));
    selected(&lib, &csv, builtin("plain"));
    apply(&mut lib, &csv, Undo);
    selected(&lib, &csv, builtin("new"));
}

#[test]
fn deletion_freezes_defaults_direct_users_and_distinct_edits_across_restart() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let csv = target(1, "csv");
    let direct = target(2, "notes");
    let variant = target(3, "csv");
    let id = saved(&mut lib, &csv);
    apply(&mut lib, &direct, Pick(Reference::Custom(id)));
    apply(&mut lib, &csv, SetDefault(DefaultScope::All));
    apply(&mut lib, &variant, edit(7));
    apply(&mut lib, &csv, edit(2));
    apply(&mut lib, &csv, Update);
    assert!(lib.effective(&csv).scope == Some(Scope::All));
    selected(&lib, &direct, Reference::Custom(id));
    assert!(lib.style(&csv.family, id) == Some(("Blå sky", &value(2))));
    let notes = target(4, "notes");
    apply(&mut lib, &notes, edit(8));
    apply(&mut lib, &notes, SetDefault(DefaultScope::Type));
    apply(&mut lib, &csv, Delete(id));
    let lib = load(&dir);
    assert!(lib.style(&csv.family, id).is_none());
    for (t, n) in [
        (&direct, 2),
        (&csv, 2),
        (&variant, 7),
        (&target(9, "notes"), 8),
        (&target(10, "csv"), 2),
    ] {
        assert!(
            lib.effective(t).choice
                == Choice::Edited {
                    base: None,
                    value: value(n)
                }
        );
    }
}

#[test]
fn edits_revert_to_the_base_and_one_gesture_undoes_together() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let t = target(1, "csv");
    apply(&mut lib, &t, edit(3));
    assert!(matches!(
        lib.change(lib.revision(), &t, Update),
        Err(Error::Invalid)
    ));
    apply(&mut lib, &t, edit(0));
    assert!(lib.effective(&t).scope.is_none());
    let id = saved(&mut lib, &t);
    let run = Some(lib.revision());
    for n in 2..6 {
        apply(
            &mut lib,
            &t,
            Edit {
                value: value(n),
                builtin: None,
                run,
            },
        );
    }
    apply(&mut lib, &t, Undo);
    selected(&lib, &t, Reference::Custom(id));
    apply(&mut lib, &t, edit(4));
    apply(&mut lib, &t, edit(1));
    selected(&load(&dir), &t, Reference::Custom(id));
}

#[test]
fn names_and_ids_survive_restart_and_undo_never_recycles_ids() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let t = target(1, "csv");
    let id = saved(&mut lib, &t);
    apply(&mut lib, &t, Rename(id, "Ink".into()));
    let copy = || Duplicate {
        name: "Copy".into(),
        source: Reference::Custom(id),
        builtin: None,
    };
    let first = apply(&mut lib, &t, copy()).expect("first");
    apply(&mut lib, &t, Undo);
    let mut lib = load(&dir);
    assert!(!lib.can_undo());
    let second = apply(&mut lib, &t, copy()).expect("second");
    assert!(first != second);
    assert!(lib.style(&t.family, second) == Some(("Copy", &value(1))));
    assert!(matches!(
        lib.change(lib.revision(), &t, Rename(second, "INK".into())),
        Err(Error::NameTaken)
    ));
    assert!(matches!(
        lib.change(lib.revision(), &t, Pick(Reference::Custom(first))),
        Err(Error::UnknownStyle)
    ));
    selected(&lib, &t, Reference::Custom(id));
}

#[test]
fn missing_stale_busy_and_invalid_inputs_never_overwrite() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().canonicalize().expect("root");
    let path = root.join("styles");
    let t = target(1, "csv");
    let mut lib = load(&dir);
    let mut missing = load(&dir);
    assert!(lib.is_missing());
    apply(&mut lib, &t, Reset(Scope::All));
    assert!(!path.exists());
    let old = lib.revision();
    apply(&mut lib, &t, edit(2));
    assert!(matches!(lib.change(old, &t, Undo), Err(Error::Stale)));
    assert!(matches!(
        missing.change(missing.revision(), &t, edit(1)),
        Err(Error::Stale)
    ));
    let before = lib.revision();
    let mut other = load(&dir);
    let lock = fs::File::create(root.join("styles.lock")).expect("lock");
    lock.lock().expect("held");
    assert!(matches!(lib.change(before, &t, Undo), Err(Error::Busy)));
    drop(lock);
    apply(&mut other, &t, edit(4));
    let bytes = fs::read(&path).expect("saved");
    assert!(matches!(lib.change(before, &t, Undo), Err(Error::Stale)));
    assert!(lib.revision() == before && lib.can_undo());
    assert_eq!(fs::read(&path).expect("unchanged"), bytes);
    drop(other);
    drop(lib);
    for bad in [
        "",
        "styles 2 0\n",
        "styles 1 00000000000000000000\nf x\na unknown bplain\n",
        "styles 1 00000000000000000001\nf x\na all c1\n",
        "styles 1 00000000000000000000\nv 1 zz\n",
        "styles 1 00000000000000000000\nf x\na all ba\na all bb\n",
    ] {
        fs::write(&path, bad).expect("fixture");
        assert!(matches!(Library::load(&root), Err(Error::Invalid)));
        assert_eq!(fs::read(&path).expect("unchanged"), bad.as_bytes());
    }
    fs::write(&path, vec![b'x'; MAX_BYTES + 1]).expect("oversize");
    assert!(Library::load(&root).is_err());
    assert!(Value::new(0, &[1]).is_err());
    assert!(Value::new(1, &[0; MAX_VALUE_BYTES + 1]).is_err());
}

#[test]
fn rejected_growth_preserves_disk_and_undo() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let t = target(1, "csv");
    let copy = |n: u8| Duplicate {
        name: format!("Style {n}"),
        source: builtin("plain"),
        builtin: Some(Value::new(1, &[n; MAX_VALUE_BYTES]).expect("maximum size")),
    };
    for n in 1..8 {
        apply(&mut lib, &t, copy(n));
    }
    let before = lib.revision();
    let path = dir.path().join("styles");
    let bytes = fs::read(&path).expect("saved");
    assert!(matches!(
        lib.change(before, &t, copy(8)),
        Err(Error::TooLarge)
    ));
    assert!(lib.revision() == before);
    assert_eq!(fs::read(path).expect("unchanged"), bytes);
    apply(&mut lib, &t, Undo);
    assert_eq!(load(&dir).styles(&t.family).count(), 6);
}

#[test]
fn reverting_a_gesture_restores_edited_and_detached_inheritance() {
    for detached in [false, true] {
        let dir = tempfile::tempdir().expect("dir");
        let t = target(1, "csv");
        let mut lib = load(&dir);
        if detached {
            let id = saved(&mut lib, &t);
            apply(&mut lib, &t, Delete(id));
        } else {
            apply(&mut lib, &t, edit(1));
        }
        apply(&mut lib, &t, SetDefault(DefaultScope::Type));
        let mut lib = load(&dir);
        let run = Some(lib.revision());
        for n in [2, 1] {
            apply(
                &mut lib,
                &t,
                Edit {
                    value: value(n),
                    builtin: Some(value(0)),
                    run,
                },
            );
        }
        assert!(!lib.can_undo());
        let mut lib = load(&dir);
        assert!(lib.effective(&t).scope == Some(Scope::Type(t.kind.clone())));
        let other = target(2, "csv");
        apply(&mut lib, &other, Pick(builtin("fresh")));
        apply(&mut lib, &other, SetDefault(DefaultScope::Type));
        selected(&load(&dir), &t, builtin("fresh"));
    }
}

#[test]
fn save_as_requires_edits_and_duplicate_leaves_selection_alone() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let t = target(1, "csv");
    let save = || SaveAs {
        name: "Copy".into(),
    };
    assert!(matches!(
        lib.change(lib.revision(), &t, save()),
        Err(Error::Invalid)
    ));
    assert!(lib.is_missing() && !lib.can_undo());
    let id = apply(
        &mut lib,
        &t,
        Duplicate {
            name: "Copy".into(),
            source: builtin("plain"),
            builtin: Some(value(0)),
        },
    )
    .expect("copy");
    selected(&lib, &t, builtin("plain"));
    apply(&mut lib, &t, Pick(Reference::Custom(id)));
    let before = lib.revision();
    assert!(matches!(
        lib.change(
            before,
            &t,
            SaveAs {
                name: "Other".into()
            }
        ),
        Err(Error::Invalid)
    ));
    assert!(before == lib.revision());
    selected(&load(&dir), &t, Reference::Custom(id));
}

// Seed the checked file directly to avoid thousands of synchronous writes.
fn crowded(users: usize, slot: usize) -> String {
    let mut text = format!("styles 1 {:020}\n", slot + 1);
    for n in 0..=slot {
        writeln!(text, "v 1 {n:02x}").expect("value");
    }
    writeln!(text, "f table\ns 1 {slot} A").expect("style");
    for n in 0..slot {
        writeln!(text, "s {} {n} B{n}", n + 2).expect("other style");
    }
    for file in 1..=users {
        writeln!(text, "a f{file:032x} c1").expect("file");
    }
    assert!(text.len() <= MAX_BYTES);
    text
}

#[test]
fn every_admitted_direct_user_can_detach_even_at_the_size_limit() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().canonicalize().expect("root");
    let path = root.join("styles");
    for (users, slot) in [(3300, 0), (3200, 100)] {
        fs::write(&path, crowded(users, slot)).expect("fixture");
        let mut lib = load(&dir);
        let t = target(1, "csv");
        let id = lib.styles(&t.family).next().expect("first").0;
        apply(&mut lib, &t, Delete(id));
        let restored = load(&dir);
        let detached = Choice::Edited {
            base: None,
            value: Value::new(1, &[slot as u8]).expect("value"),
        };
        for file in 1..=users {
            assert!(restored.choice(&t.family, &Scope::File(file as u128)) == Some(&detached));
        }
    }
    fs::write(&path, crowded(3300, 100)).expect("fixture");
    assert!(matches!(Library::load(&root), Err(Error::TooLarge)));
}

#[test]
fn updating_from_another_type_relinks_matching_edits_and_restores_inheritance() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let csv = target(1, "csv");
    let notes = target(2, "notes");
    let direct = target(3, "other");
    let distinct = target(4, "csv");
    let all = target(5, "tsv");
    let id = saved(&mut lib, &csv);
    let custom = Reference::Custom(id);
    apply(&mut lib, &direct, Pick(builtin("other-default")));
    apply(&mut lib, &direct, SetDefault(DefaultScope::Type));
    for t in [&notes, &direct, &all] {
        apply(&mut lib, t, Pick(custom.clone()));
        apply(&mut lib, t, edit(2));
    }
    apply(&mut lib, &csv, edit(2));
    apply(&mut lib, &csv, SetDefault(DefaultScope::Type));
    apply(&mut lib, &distinct, edit(7));
    apply(&mut lib, &all, SetDefault(DefaultScope::All));
    apply(&mut lib, &notes, Update);
    let mut lib = load(&dir);
    for t in [&csv, &notes, &direct, &all] {
        selected(&lib, t, custom.clone());
    }
    assert!(lib.effective(&notes).scope == Some(Scope::All));
    assert!(lib.effective(&csv).scope == Some(Scope::Type(csv.kind.clone())));
    assert!(
        lib.effective(&distinct).choice
            == Choice::Edited {
                base: Some(custom.clone()),
                value: value(7)
            }
    );
    let run = Some(lib.revision());
    assert!(matches!(
        lib.change(
            lib.revision(),
            &csv,
            SaveAs {
                name: "Copy".into()
            }
        ),
        Err(Error::Invalid)
    ));
    for n in [3, 2] {
        apply(
            &mut lib,
            &csv,
            Edit {
                value: value(n),
                builtin: None,
                run,
            },
        );
    }
    assert!(!lib.can_undo());
    assert!(lib.choice(&csv.family, &Scope::File(csv.file)).is_none());
    let other = target(6, "csv");
    apply(&mut lib, &other, Pick(builtin("fresh")));
    apply(&mut lib, &other, SetDefault(DefaultScope::Type));
    selected(&load(&dir), &csv, builtin("fresh"));
}

#[test]
fn matching_file_edits_resume_inheritance_after_restart_and_update() {
    let dir = tempfile::tempdir().expect("dir");
    let mut lib = load(&dir);
    let a = target(1, "csv");
    let b = target(2, "tsv");
    let different = target(3, "notes");
    let explicit = target(4, "csv");
    let id = saved(&mut lib, &a);
    let custom = Reference::Custom(id);
    apply(&mut lib, &explicit, Pick(custom.clone()));
    apply(&mut lib, &a, SetDefault(DefaultScope::All));
    apply(&mut lib, &different, Pick(builtin("notes")));
    apply(&mut lib, &different, SetDefault(DefaultScope::Type));
    apply(&mut lib, &different, Pick(custom.clone()));
    for t in [&a, &b, &different] {
        apply(&mut lib, t, edit(2));
    }

    let mut lib = load(&dir);
    apply(&mut lib, &a, Update);
    apply(&mut lib, &a, Undo);
    for t in [&a, &b, &different] {
        assert!(
            lib.effective(t).choice
                == Choice::Edited {
                    base: Some(custom.clone()),
                    value: value(2),
                }
        );
    }
    apply(&mut lib, &a, Update);
    let mut lib = load(&dir);
    for t in [&a, &b] {
        assert!(lib.effective(t).scope == Some(Scope::All));
    }
    apply(&mut lib, &a, Pick(builtin("fresh")));
    apply(&mut lib, &a, SetDefault(DefaultScope::All));
    let lib = load(&dir);
    selected(&lib, &b, builtin("fresh"));
    for t in [&different, &explicit] {
        assert!(lib.effective(t).scope == Some(Scope::File(t.file)));
        selected(&lib, t, custom.clone());
    }
}

#[test]
fn reject_persisted_custom_edits_identical_to_their_definition() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().canonicalize().expect("root");
    let path = root.join("styles");
    for scope in ["all", "tcsv", "f00000000000000000000000000000001:csv"] {
        let text =
            format!("styles 1 00000000000000000001\nv 1 01\nf table\ns 1 0 Sky\na {scope} c1 0\n");
        fs::write(&path, &text).expect("fixture");
        assert!(matches!(Library::load(&root), Err(Error::Invalid)));
        assert_eq!(fs::read_to_string(&path).expect("unchanged"), text);
    }
}
