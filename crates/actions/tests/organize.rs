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
    let open = Impact {
        open: true,
        ..clean
    };
    for origin in [Origin::Client, Origin::Native] {
        for impact in [clean, open] {
            assert_eq!(
                trash.review(origin, Preview::Ready, impact),
                Ok(Review::Trash)
            );
        }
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
    let stale = Outcome::Refused(Reason::Stale);
    let mut host = ReviewHost::default();
    for change in [false, true] {
        let id = host.prepare(Review::Trash).expect("fresh plan");
        host.approve(id).expect("fresh plan");
        if change {
            host.change_impact();
        } else {
            host.expire_approval(id);
        }
        assert_eq!(host.commit(id, Outcome::Applied), stale);
        assert_eq!(host.approve(id), Err(Reason::Stale));
        assert_eq!(host.commit(id, Outcome::Applied), stale);
        assert_eq!(host.calls(), 0);
    }
    assert_eq!(host.effects(), 0);

    for (outcome, effects) in [
        (Outcome::FailedBeforeEffect(Reason::NoTrash), 0),
        (Outcome::OutcomeUnknown, 1),
        (Outcome::AppliedWithWarning(Reason::RefreshFailed), 1),
    ] {
        let mut host = ReviewHost::default();
        let id = host.prepare(Review::Trash).expect("fresh plan");
        host.approve(id).expect("person accepts");
        assert_eq!(host.commit(id, outcome), outcome);
        assert_eq!(host.calls(), 1);
        assert_eq!(host.commit(id, Outcome::Applied), stale);
        assert_eq!(host.calls(), 1);
        assert_eq!(host.effects(), effects);
    }
}

#[cfg(feature = "test-support")]
#[test]
fn only_the_current_trash_approval_dispatches_once() {
    use pell_actions::browse::organize::{Outcome, ReviewHost};
    let trash = Operation::Trash { entry: 1 };
    for origin in [Origin::Client, Origin::Native] {
        let review = trash
            .review(origin, Preview::Ready, Impact::default())
            .expect("eligible");
        let mut host = ReviewHost::default();
        let id = host.prepare(review).expect("fresh plan");
        let mut other = ReviewHost::default();
        let foreign = other.prepare(review).expect("another plan");
        assert_eq!(host.approve(foreign), Err(Reason::Stale));
        assert_eq!(
            host.commit(id, Outcome::Applied),
            Outcome::Refused(Reason::ApprovalRequired)
        );
        assert_eq!(host.calls(), 0);
        host.approve(id).expect("person accepts");
        assert_eq!(host.approve(id), Err(Reason::Stale));
        assert_eq!(host.calls(), 0);
        assert_eq!(host.commit(id, Outcome::Applied), Outcome::Applied);
        assert_eq!(
            host.commit(id, Outcome::Applied),
            Outcome::Refused(Reason::Stale)
        );
        assert_eq!(host.calls(), 1);
        assert_eq!(host.effects(), 1);
    }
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
fn closed_trash_needs_fresh_person_approval_for_both_origins() {
    use pell_actions::browse::organize::{ImpactId, TrashDecision, TrashImpact};
    let impact = |generation| TrashImpact::new(generation, Vec::new(), Impact::default());
    for origin in [Origin::Client, Origin::Native] {
        let calls = std::cell::Cell::new(0);
        let prepare = || {
            let plan = || calls.set(calls.get() + 1);
            let decision = TrashDecision::prepare(plan, impact(1), origin).expect("review");
            assert!(decision.needs_confirmation());
            let ImpactId::Review(id) = decision.list().id() else {
                panic!("unblocked")
            };
            (decision, id)
        };
        let (mut changed, id) = prepare();
        assert_eq!(changed.approve(id, &impact(2)), Err(Reason::Stale));
        assert!(matches!(
            changed.consume(id, &impact(1), |_| panic!("unapproved")),
            Err(Reason::ApprovalRequired)
        ));
        assert_eq!(calls.get(), 0);

        let old = {
            let (mut cancelled, id) = prepare();
            cancelled.approve(id, &impact(1)).expect("person accepts");
            id
        };
        assert_eq!(calls.get(), 0);

        let (mut decision, fresh) = prepare();
        assert_ne!(old, fresh);
        assert_eq!(decision.approve(old, &impact(1)), Err(Reason::Stale));
        decision.approve(fresh, &impact(1)).expect("person accepts");
        let dispatch = decision
            .consume(fresh, &impact(1), |_| Ok(()))
            .expect("approved plan");
        dispatch();
        assert_eq!(calls.get(), 1);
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

mod permanent {
    use pell_actions::{
        OpenId,
        browse::{
            EntryKind,
            organize::{AffectedTab, Impact, Reason, permanent::*},
        },
    };

    fn snapshot() -> Evidence {
        let tabs = [false, true]
            .into_iter()
            .map(|other_window| Tab {
                row: AffectedTab {
                    id: OpenId::new(),
                    label: "a.md".into(),
                    location: "notes".into(),
                    other_window,
                    state: Impact {
                        open: true,
                        ..Impact::default()
                    },
                },
                saved_version: Some(7),
            })
            .collect();
        Evidence {
            selection: vec![File {
                object: 1,
                parent: 2,
                name: "a.md".into(),
                kind: EntryKind::File,
                size: 3,
                modified_ns: 4,
                changed_ns: 5,
                links: 1,
                version: 7,
            }],
            generation: 6,
            tabs,
            additional: Impact::default(),
        }
    }

    #[derive(Default)]
    struct Host {
        question: Option<Decision>,
        approval: Option<Approval>,
        calls: usize,
    }

    impl Host {
        fn ask(&mut self, current: &Evidence) -> Result<DecisionId, Reason> {
            self.dismiss();
            let question = Decision::prepare(current.clone())?;
            assert_eq!(question.evidence(), current);
            let id = question.id();
            self.question = Some(question);
            Ok(id)
        }

        fn dismiss(&mut self) {
            self.question = None;
            self.approval = None;
        }

        fn accept(&mut self, id: DecisionId, current: &Evidence) -> Result<(), Reason> {
            let question = self.question.take().ok_or(Reason::Stale)?;
            self.approval = Some(question.approve(id, current)?);
            Ok(())
        }

        fn commit(
            &mut self,
            current: &Evidence,
            check: impl FnOnce() -> Result<(), Reason>,
            result: Result<(), PermanentFailure>,
        ) -> Result<Outcome, Reason> {
            let approval = self.approval.take().ok_or(Reason::ApprovalRequired)?;
            let plan = approval.consume(current, check)?;
            assert_eq!(plan.evidence(), current);
            Ok(self.record(plan, result))
        }

        fn record(&mut self, plan: ConsumedPlan, result: Result<(), PermanentFailure>) -> Outcome {
            self.calls += 1;
            plan.finish(result)
        }

        fn no_entry(&mut self, current: &Evidence, calls: usize) {
            assert_eq!(
                self.commit(current, || panic!("no approval"), Ok(())),
                Err(Reason::ApprovalRequired)
            );
            assert_eq!(self.calls, calls);
        }
    }

    #[test]
    fn only_one_regular_single_link_file_with_complete_clean_impact_can_be_asked_about() {
        let mut host = Host::default();
        let mut reject = |change: fn(&mut Evidence)| {
            let mut current = snapshot();
            change(&mut current);
            assert!(host.ask(&current).is_err());
            assert!(host.question.is_none());
            host.no_entry(&current, 0);
        };
        reject(|e| e.selection.clear());
        reject(|e| e.selection.push(e.selection[0].clone()));
        reject(|e| e.selection[0].kind = EntryKind::Folder);
        reject(|e| e.selection[0].kind = EntryKind::Link);
        reject(|e| e.selection[0].kind = EntryKind::Unavailable);
        reject(|e| e.selection[0].links = 0);
        reject(|e| e.selection[0].links = 2);
        reject(|e| e.selection[0].name = "../a.md".into());
        reject(|e| e.tabs[1].row.id = e.tabs[0].row.id);
        reject(|e| e.tabs[1].saved_version = None);
        reject(|e| e.tabs[1].saved_version = Some(8));
        reject(|e| e.tabs[1].row.state.open = false);
        reject(|e| e.tabs[1].row.state.dirty = true);
        reject(|e| e.tabs[1].row.state.busy = true);
        reject(|e| e.tabs[1].row.state.incomplete = true);
        reject(|e| e.tabs[1].row.state.unresolved = true);
        reject(|e| e.additional.open = true);
        reject(|e| e.additional.dirty = true);
        reject(|e| e.additional.busy = true);
        reject(|e| e.additional.incomplete = true);
        reject(|e| e.additional.unresolved = true);
    }

    #[test]
    fn each_changed_fact_spends_the_question_or_approval_before_any_extra_check() {
        let current = snapshot();
        let changed = |change: fn(&mut Evidence)| {
            let mut other = current.clone();
            change(&mut other);
            let mut host = Host::default();
            let id = host.ask(&current).expect("question");
            assert_eq!(host.accept(id, &other), Err(Reason::Stale));
            assert_eq!(host.accept(id, &current), Err(Reason::Stale));
            host.no_entry(&current, 0);

            let fresh = host.ask(&current).expect("new question");
            host.accept(fresh, &current).expect("accept");
            assert_eq!(
                host.commit(&other, || panic!("policy must reject"), Ok(())),
                Err(Reason::Stale)
            );
            host.no_entry(&current, 0);
        };
        changed(|e| e.selection.clear());
        changed(|e| e.selection[0].object += 1);
        changed(|e| e.selection[0].parent += 1);
        changed(|e| e.selection[0].name = "A.md".into());
        changed(|e| e.selection[0].kind = EntryKind::Folder);
        changed(|e| e.selection[0].size += 1);
        changed(|e| e.selection[0].modified_ns += 1);
        changed(|e| e.selection[0].changed_ns += 1);
        changed(|e| e.selection[0].links += 1);
        changed(|e| e.selection[0].version += 1);
        changed(|e| e.generation += 1);
        changed(|e| e.tabs.truncate(1));
        changed(|e| e.tabs[1].saved_version = Some(8));
        changed(|e| e.tabs[1].row.id = OpenId::new());
        changed(|e| e.tabs[1].row.label.push('x'));
        changed(|e| e.tabs[1].row.location.push('x'));
        changed(|e| e.tabs[1].row.other_window = false);
        changed(|e| e.tabs[1].row.state.open = false);
        changed(|e| e.tabs[1].row.state.busy = true);
        changed(|e| e.tabs[1].row.state.dirty = true);
        changed(|e| e.tabs[1].row.state.incomplete = true);
        changed(|e| e.tabs[1].row.state.unresolved = true);
        changed(|e| e.additional.open = true);
        changed(|e| e.additional.dirty = true);
        changed(|e| e.additional.busy = true);
        changed(|e| e.additional.incomplete = true);
        changed(|e| e.additional.unresolved = true);
    }

    #[test]
    fn foreign_and_replaced_answers_and_failed_checks_leave_no_authority() {
        let current = snapshot();
        let mut host = Host::default();
        let foreign = Host::default().ask(&current).expect("other host");
        let replaced = host.ask(&current).expect("old question");
        for wrong in [replaced, foreign] {
            let id = host.ask(&current).expect("replacement");
            assert_ne!(id, wrong);
            assert_eq!(host.accept(wrong, &current), Err(Reason::Stale));
            assert_eq!(host.accept(id, &current), Err(Reason::Stale));
            host.no_entry(&current, 0);
        }
        let id = host.ask(&current).expect("new question");
        host.accept(id, &current).expect("approve");
        assert_eq!(
            host.commit(&current, || Err(Reason::Denied), Ok(())),
            Err(Reason::Denied)
        );
        assert_eq!(host.accept(id, &current), Err(Reason::Stale));
        host.no_entry(&current, 0);
    }

    #[test]
    fn dismissal_or_supersession_discards_even_an_unspent_approval() {
        let current = snapshot();
        let mut host = Host::default();
        // These native exits all mean disposal. No UI events are generated.
        for exit in [
            "cancel",
            "escape",
            "popup close",
            "window close",
            "quit",
            "drop",
            "replace",
        ] {
            for approved in [false, true] {
                let id = host.ask(&current).expect("question");
                if approved {
                    host.accept(id, &current).expect("approve");
                }
                match exit {
                    "replace" => {
                        let fresh = host.ask(&current).expect("replacement");
                        assert_ne!(fresh, id);
                    }
                    "drop" => {
                        drop(host.question.take());
                        drop(host.approval.take());
                    }
                    _ => host.dismiss(),
                }
                assert_eq!(host.accept(id, &current), Err(Reason::Stale), "{exit}");
                host.no_entry(&current, 0);
            }
        }
    }

    #[test]
    fn count_entry_once_even_when_the_result_is_lost_or_verified_unchanged() {
        for (result, expected) in [
            (
                Err(PermanentFailure::VerifiedUnchanged),
                Outcome::RefusedUnchanged,
            ),
            (Err(PermanentFailure::Unverified), Outcome::Unknown),
            (Ok(()), Outcome::Done),
        ] {
            for open in [true, false] {
                let mut current = snapshot();
                if !open {
                    current.tabs.clear();
                }
                let mut host = Host::default();
                let id = host.ask(&current).expect("eligible");
                host.no_entry(&current, 0);
                host.accept(id, &current).expect("approve");
                assert_eq!(host.accept(id, &current), Err(Reason::Stale));
                assert_eq!(host.calls, 0);
                assert_eq!(host.commit(&current, || Ok(()), result), Ok(expected));
                assert_eq!(host.accept(id, &current), Err(Reason::Stale));
                host.no_entry(&current, 1);
            }
        }
    }
}
