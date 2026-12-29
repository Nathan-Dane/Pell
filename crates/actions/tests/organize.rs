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
