use pell_actions::browse::organize::{
    Destination, Impact, Operation, Origin, Preview, Reason, Review, ReviewSlot, Right,
    validate_name,
};

#[test]
fn no_disclosure_or_effect_implies_another() {
    let at = Destination::Entry(1);
    let name = String::from("a");
    for (op, right) in [
        (
            Operation::NewFile {
                at,
                name: name.clone(),
            },
            Right::NewFile,
        ),
        (
            Operation::NewFolder {
                at,
                name: name.clone(),
            },
            Right::NewFolder,
        ),
        (
            Operation::Duplicate {
                entry: 1,
                name: name.clone(),
            },
            Right::DuplicateSaved,
        ),
        (Operation::Rename { entry: 1, name }, Right::Rename),
        (
            Operation::Move {
                entry: 1,
                to: Destination::Root,
            },
            Right::Move,
        ),
        (Operation::Trash { entry: 1 }, Right::Trash),
        (Operation::Reveal { item: at }, Right::RevealExternal),
    ] {
        assert_eq!(op.required_rights(), &[right]);
    }
    assert_eq!(
        Operation::CopyPath { item: at }.required_rights(),
        &[Right::CopyPath, Right::ClipboardWrite]
    );
    assert_eq!(
        Operation::CopyRelativePath { item: at }.required_rights(),
        &[Right::CopyRelativePath, Right::ClipboardWrite]
    );
}

#[test]
fn one_leaf_only_without_normalizing_input() {
    for name in ["", ".", "..", "../x", "a/", "a/.", "a//b", "/a", "a\0b"] {
        assert_eq!(validate_name(name), Err(Reason::InvalidName));
    }
    for name in [".env", "Å.csv", "a.b.c"] {
        assert_eq!(validate_name(name), Ok(()));
    }
}

#[test]
fn trash_checks_the_entire_impact_even_after_native_intent() {
    let trash = Operation::Trash { entry: 1 };
    let clean = Impact::default();
    for preview in [Preview::Unchanged, Preview::ExtensionChange] {
        for impact in [
            clean,
            Impact {
                dirty: true,
                ..clean
            },
        ] {
            assert_eq!(
                trash.review(Origin::Client, preview, impact),
                Err(Reason::Stale)
            );
        }
    }
    assert_eq!(
        trash.review(Origin::Native, Preview::Ready, clean),
        Ok(Review::None)
    );
    assert_eq!(
        trash.review(Origin::Client, Preview::Ready, clean),
        Ok(Review::Trash)
    );
    let open = Impact {
        open: true,
        ..clean
    };
    for origin in [Origin::Client, Origin::Native] {
        assert_eq!(
            trash.review(origin, Preview::Ready, open),
            Ok(Review::Trash)
        );
        for (impact, reason) in [
            (
                Impact {
                    dirty: true,
                    ..open
                },
                Reason::Dirty,
            ),
            (Impact { busy: true, ..open }, Reason::Busy),
            (
                Impact {
                    incomplete: true,
                    ..open
                },
                Reason::Incomplete,
            ),
            (
                Impact {
                    unresolved: true,
                    ..open
                },
                Reason::Unverified,
            ),
        ] {
            assert_eq!(trash.review(origin, Preview::Ready, impact), Err(reason));
        }
        let dirty = Impact {
            dirty: true,
            ..open
        };
        let duplicate = Operation::Duplicate {
            entry: 1,
            name: "copy".into(),
        };
        assert_eq!(
            duplicate.review(origin, Preview::Ready, dirty),
            Ok(Review::SavedBytes)
        );
        let rename = Operation::Rename {
            entry: 1,
            name: "new".into(),
        };
        assert_eq!(
            rename.review(origin, Preview::ExtensionChange, dirty),
            Ok(Review::Extension)
        );
        assert_eq!(
            rename.review(origin, Preview::Ready, dirty),
            Ok(Review::None)
        );
    }
}

#[test]
fn incomplete_duplicate_cannot_skip_review_or_request_saved_bytes_approval() {
    let duplicate = Operation::Duplicate {
        entry: 1,
        name: "copy".into(),
    };
    for origin in [Origin::Client, Origin::Native] {
        for dirty in [false, true] {
            let impact = Impact {
                open: true,
                dirty,
                incomplete: true,
                ..Impact::default()
            };
            assert_eq!(
                duplicate.review(origin, Preview::Ready, impact),
                Err(Reason::Incomplete)
            );
        }
    }
}

#[test]
fn a_foreign_answer_or_revoked_grant_cannot_consume_a_live_review() {
    let mut slot = ReviewSlot::default();
    let mut other = ReviewSlot::default();
    let id = slot.prepare(1, Review::Trash).expect("fresh plan");
    let foreign = other.prepare(1, Review::Trash).expect("fresh plan");
    assert_eq!(slot.approve(foreign), Err(Reason::Stale));
    assert_eq!(slot.consume(id, |_| Ok(())), Err(Reason::ApprovalRequired));
    slot.approve(id).expect("fresh plan");
    assert_eq!(
        slot.consume(id, |_| Err(Reason::Denied)),
        Err(Reason::Denied)
    );
    assert_eq!(slot.consume(id, |_| Ok(())), Err(Reason::Stale));
}

#[cfg(feature = "test-support")]
#[test]
fn stale_reviews_never_dispatch_and_lost_receipts_never_repeat() {
    use pell_actions::browse::organize::{Outcome, ReviewHost};
    let mut host = ReviewHost::default();
    for change in [false, true] {
        let id = host.prepare(Review::Trash).expect("fresh plan");
        host.approve(id).expect("fresh plan");
        if change {
            host.change_impact();
        } else {
            host.expire_approval(id);
        }
        assert_eq!(
            host.commit(id, Outcome::Applied),
            Outcome::Refused(Reason::Stale)
        );
    }
    assert_eq!(host.effects(), 0);
    let id = host.prepare(Review::Trash).expect("fresh plan");
    host.approve(id).expect("fresh plan");
    assert_eq!(
        host.commit(id, Outcome::OutcomeUnknown),
        Outcome::OutcomeUnknown
    );
    assert_eq!(
        host.commit(id, Outcome::Applied),
        Outcome::Refused(Reason::Stale)
    );
    assert_eq!(host.effects(), 1);
}

#[test]
fn blocked_rows_cannot_approve_or_route_a_new_question() {
    use pell_actions::{
        OpenId,
        browse::organize::{AffectedTab, ImpactId, TrashDecision, TrashImpact},
    };
    let ids = [OpenId::new(), OpenId::new()];
    let snapshot = |generation, dirty| {
        TrashImpact::new(
            generation,
            ids.iter()
                .enumerate()
                .map(|(i, id)| AffectedTab {
                    id: *id,
                    label: "a.md".into(),
                    location: format!("folder {i}"),
                    other_window: i > 0,
                    state: Impact {
                        open: true,
                        dirty: dirty && i > 0,
                        ..Impact::default()
                    },
                })
                .collect(),
            Impact::default(),
        )
    };
    let blocked = TrashDecision::prepare("source", snapshot(1, true), Origin::Native)
        .expect("blocked review");
    let list = blocked.list();
    assert!(matches!(list.id(), ImpactId::Blocked(_)));
    assert_eq!(list.reason(), Some(Reason::Dirty));
    assert_ne!(list.items()[0].location, list.items()[1].location);
    assert!(
        blocked
            .resolve(list.id(), ids[1], &snapshot(1, true))
            .expect("other tab")
            .other_window
    );
    assert_eq!(
        blocked.resolve(list.id(), ids[1], &snapshot(2, true)),
        Err(Reason::Stale)
    );
    let mut clean =
        TrashDecision::prepare("source", snapshot(2, false), Origin::Native).expect("clean review");
    assert!(clean.needs_confirmation());
    assert_eq!(
        clean.resolve(list.id(), ids[0], &snapshot(2, false)),
        Err(Reason::Stale)
    );
    let ImpactId::Review(plan) = clean.list().id() else {
        panic!("expected clean confirmation")
    };
    clean
        .approve(plan, &snapshot(2, false))
        .expect("person accepts");
    assert_eq!(
        clean.consume(plan, &snapshot(3, true), |_| panic!("stale impact")),
        Err(Reason::Stale)
    );
}

#[test]
fn closed_trash_needs_person_approval_only_for_the_client() {
    use pell_actions::browse::organize::{ImpactId, TrashDecision, TrashImpact};
    let impact = || TrashImpact::new(1, Vec::new(), Impact::default());
    for origin in [Origin::Client, Origin::Native] {
        let decision = TrashDecision::prepare(42, impact(), origin).expect("review");
        let ImpactId::Review(plan) = decision.list().id() else {
            panic!("unblocked")
        };
        let result = decision.consume(plan, &impact(), |_| Ok(()));
        assert_eq!(
            result,
            if origin == Origin::Native {
                Ok(42)
            } else {
                Err(Reason::ApprovalRequired)
            }
        );
    }
}

#[test]
fn relocation_requires_the_same_pick_and_a_real_listed_child() -> std::io::Result<()> {
    use pell_actions::browse::{BrowseFiles, FolderBatch, organize::MoveRequest};
    let temp = tempfile::tempdir()?;
    let path = temp.path().canonicalize()?;
    std::fs::create_dir(path.join("folder"))?;
    std::fs::write(path.join("a.md"), b"saved")?;
    let open = || {
        BrowseFiles::Native
            .open(path.clone())
            .expect("picked folder")
    };
    let root = open();
    let FolderBatch::Complete(entries) = root.folder().list().expect("list").next_batch(|| false)
    else {
        panic!("small listing");
    };
    let entry = entries.iter().find(|e| e.name() == "a.md").expect("note");
    let folder = entries.iter().find_map(|e| e.folder()).expect("folder");
    assert!(matches!(
        MoveRequest::move_to(entry, open().folder()),
        Err(Reason::Denied)
    ));
    assert!(matches!(
        MoveRequest::rename(entry, "../escape"),
        Err(Reason::InvalidName)
    ));
    let request = MoveRequest::move_to(entry, folder).expect("same pick");
    let evidence = request.pin().expect("pin");
    assert_eq!(evidence.name(), "a.md");
    evidence.revalidate().expect("still there");
    assert_eq!(std::fs::read(path.join("a.md"))?, b"saved");
    assert!(!path.join("folder/a.md").try_exists()?);
    Ok(())
}
