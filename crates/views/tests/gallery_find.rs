use pell_navigation::{Affinity, Anchor};
use pell_views::presentation::gallery_documents::{Collection, DocumentId, Sample};
use pell_views::presentation::gallery_find::{
    Document, Finder, Focus, HARBOR_NOTES, Landmark, QUERY_BYTES, Summary, Surface,
};
use pell_views::source::{Selection, Zoom};

fn workspace_harbor() -> Document {
    Collection::new(Sample::Many)
        .view()
        .rows()
        .iter()
        .find(|row| row.id == DocumentId::HarborNotes)
        .expect("Harbor tab")
        .find_document()
}

#[test]
fn workspace_edit_requeries_and_retires_old_callbacks() {
    let harbor = workspace_harbor();
    let mut find = Finder::new(harbor);
    assert!(find.view().revision_target().is_none());
    find.bind_reading(harbor, None);
    let open = find.view().open_from_reading();
    find.activate(open).expect("open Find");
    let field = find.view().target();
    assert!(find.set_query(&field, "tide"));
    let results = find.view().results().expect("results");
    find.activate(results).expect("open Results");
    let field = find.view().target();
    let replaced = harbor.text.rfind("\n\n").expect("last paragraph") + 2;
    let viewport = find.begin_viewport_report();
    assert!(find.record_reading(
        &viewport,
        replaced + 1,
        Some(Selection::caret(Anchor {
            byte: replaced + 1,
            affinity: Affinity::After,
        })),
        Zoom::default(),
    ));
    let hit = find.view().hits().next().expect("original hit");
    find.activate(hit.select).expect("original match");
    let stale_hit = find.view().hits().next().expect("refreshed hit").select;
    let viewport = find.begin_viewport_report();
    let revision = find.view().revision_target().expect("Harbor revision");
    find.simulate_edit(&revision).expect("simulated edit");

    assert!(!find.set_query(&field, "late input"));
    assert!(!find.record_anchor(&viewport, 0));
    assert!(find.activate(stale_hit).is_none());
    assert!(find.simulate_edit(&revision).is_none());
    assert!(find.view().back().is_none());
    assert!(find.view().reading_state().selection().is_none());
    assert_eq!(&find.view().text()[..replaced], &harbor.text[..replaced]);
    assert_eq!(find.view().surface(), Surface::Results);
    assert_eq!(find.view().query(), "tide");
    assert_eq!(
        find.view().summary(),
        Summary::Matches {
            count: 3,
            current: None,
        }
    );
    let current_field = find.view().target();
    assert!(find.set_query(&current_field, "marker"));
    assert_eq!(find.view().summary(), Summary::NoMatches);
    let revision = find.view().revision_target().expect("edited revision");
    let restored = find
        .simulate_edit(&revision)
        .expect("restore original body");
    let marker = harbor.text.find("marker").expect("original word") + "marker".len();
    assert_eq!(restored.reveal, Some(marker));
    assert_eq!(find.view().text(), harbor.text);
    assert_eq!(find.view().hits().count(), 1);
    let hit = find.view().hits().next().expect("marker");
    assert_eq!(find.view().edit_span(), Some(hit.range));
    find.activate(hit.select).expect("navigate to marker");
    assert!(find.view().edit_span().is_none());
}

#[test]
fn workspace_marker_and_tab_return_preserve_independent_reading_state() {
    let harbor = workspace_harbor();
    let mut find = Finder::new(harbor);
    find.bind_reading(harbor, None);
    let selection = Selection {
        anchor: Anchor {
            byte: 11,
            affinity: Affinity::After,
        },
        head: Anchor {
            byte: 7,
            affinity: Affinity::Before,
        },
    };
    let zoom = Zoom::default().larger();
    let viewport = find.begin_viewport_report();
    assert!(find.record_reading(&viewport, 7, Some(selection), zoom));

    let open = find.view().open_from_reading();
    find.activate(open).expect("open Find");
    let field = find.view().target();
    assert!(find.set_query(&field, "tide"));
    let marker = find.view().hits().next().expect("marker for first hit");
    let offset = marker.range.start;
    assert_eq!(
        find.activate(marker.select).expect("jump").reveal,
        Some(offset)
    );
    assert!(find.view().hits().next().expect("current match").current);
    assert_eq!(find.view().reading_state().selection(), Some(selection));
    let back = find.view().back().expect("Back after marker jump");
    assert_eq!(find.activate(back).expect("Back").reveal, Some(7));

    let revision = find.view().revision_target().expect("Harbor revision");
    let edit = find.simulate_edit(&revision).expect("edit last paragraph");
    let edited = find.view().text();
    let gauge = edited.find("gauge").expect("changed word") + "gauge".len();
    assert_eq!(edit.reveal, Some(gauge));
    assert_eq!(find.view().anchor(), gauge);
    assert_eq!(find.view().reading_state().selection(), Some(selection));
    let saved = find.view().reading_state();
    let field = find.view().target();
    let hit = find.view().hits().next().expect("edited hit").select;
    let viewport = find.begin_viewport_report();
    let revision = find.view().revision_target().expect("edited revision");
    find.bind_reading(HARBOR_NOTES, Some(saved));
    assert_eq!(find.view().reading_state().anchor(), 0);
    assert!(find.view().revision_target().is_none());
    let returned = Document {
        text: Box::leak(harbor.text.to_owned().into_boxed_str()),
        ..harbor
    };
    assert_eq!(find.bind_reading(returned, Some(saved)).reveal, Some(gauge));
    let open = find.view().open_from_reading();
    find.activate(open).expect("open Find on return");
    assert!(!find.set_query(&field, "late input"));
    assert!(!find.record_reading(&viewport, 0, None, Zoom::default()));
    assert!(find.activate(hit).is_none());
    assert!(find.simulate_edit(&revision).is_none());
    assert_eq!(find.view().text(), edited);
    assert_eq!(find.view().reading_state().selection(), Some(selection));
    assert_eq!(find.view().reading_state().zoom(), zoom);
}

#[test]
fn workspace_edit_clamps_the_live_viewport_before_any_jump() {
    let harbor = workspace_harbor();
    let boundary = harbor.text.rfind("\n\n").expect("replaced paragraph") + 2;
    let zoom = Zoom::default().larger().larger();
    let mut find = Finder::new(harbor);
    find.bind_reading(harbor, None);
    let viewport = find.begin_viewport_report();
    assert!(find.record_reading(&viewport, boundary + 12, None, zoom));

    let revision = find.view().revision_target().expect("displayed revision");
    let edit = find.simulate_edit(&revision).expect("edit live viewport");
    assert_eq!(edit.reveal, Some(boundary));
    let saved = find.view().reading_state();
    assert_eq!(saved.anchor(), boundary);
    assert_eq!(saved.zoom(), zoom);
    assert!(find.view().back().is_none());
    assert_eq!(
        find.bind_reading(harbor, Some(saved)).reveal,
        Some(boundary)
    );
    assert_eq!(find.view().reading_state().zoom(), zoom);
}

#[test]
fn result_excerpts_keep_whole_context_words_and_mark_the_normalized_match() {
    let text = "Harbor walk · December 12\n\nThe wind eased before sunrise. Fifteen gulls gathered on the outer breakwater and moved into the  harbor as the tide turned.\n\nOn the next walk.";
    let mut finder = Finder::new(Document { text, outline: &[] });
    let open = finder.view().open_from_reading();
    finder.activate(open).expect("open");
    let target = finder.view().target();
    assert!(finder.set_query(&target, "harbor"));

    let excerpts: Vec<_> = finder.view().hits().map(|hit| hit.excerpt()).collect();
    let [heading, body] = excerpts.as_slice() else {
        panic!("one target per actual hit");
    };
    assert_eq!(heading.text, "Harbor walk · December 12");
    assert_eq!(body.text, "… and moved into the harbor as the tide turned.");
    assert_eq!(&heading.text[heading.matched.clone()], "Harbor");
    assert_eq!(&body.text[body.matched.clone()], "harbor");
}

#[test]
fn results_dismissal_preserves_the_exact_back_offset_and_retires_old_rows() {
    let mut finder = Finder::new(HARBOR_NOTES);
    let open = finder.view().open_from_reading();
    finder.activate(open).expect("open");
    let target = finder.view().target();
    assert!(finder.set_query(&target, "tide"));
    let report = finder.begin_viewport_report();
    assert!(finder.record_anchor(&report, 29));
    let results = finder.view().results().expect("results");
    finder.activate(results).expect("show results");
    let row = finder.view().hits().next().expect("result");
    let stale = row.select.clone();
    assert_eq!(
        finder.activate(row.select).expect("jump").reveal,
        Some(row.range.start)
    );
    let hide = finder.view().hide_results().expect("dismiss results");
    finder.activate(hide).expect("return to Quick");
    assert!(finder.activate(stale).is_none());
    assert_eq!(finder.view().query(), "tide");
    assert!(finder.view().hits().next().expect("active hit").current);
    let escape = finder.view().escape().expect("dismiss Quick");
    finder.activate(escape).expect("return to reading");
    let back = finder.view().back().expect("back");
    assert_eq!(finder.activate(back).expect("exact Back").reveal, Some(29));
    assert!(finder.view().back().is_none());
}

#[test]
fn quick_find_and_results_share_selection_and_focus_handoff() {
    let mut find = Finder::new(HARBOR_NOTES);
    let open = find.view().open_from_more();
    assert_eq!(
        find.activate(open).expect("open").focus,
        Some(Focus::QuickQuery)
    );
    let target = find.view().target();
    assert!(find.set_query(&target, "  TIDE  "));
    assert_eq!(
        find.view().summary(),
        Summary::Matches {
            count: 3,
            current: None
        }
    );

    let previous = find.view().previous().expect("previous");
    let last = find.activate(previous).expect("last");
    assert!(!last.wrapped);
    assert_eq!(
        find.view().summary(),
        Summary::Matches {
            count: 3,
            current: Some(3)
        }
    );
    let next = find.view().next().expect("next");
    assert!(find.activate(next).expect("wrap").wrapped);

    let results = find.view().results().expect("results");
    assert_eq!(
        find.activate(results).expect("results").focus,
        Some(Focus::ResultsQuery)
    );
    assert!(!find.set_query(&target, "late input"));
    assert_eq!(find.view().query(), "  TIDE  ");
    assert_eq!(
        find.view().summary(),
        Summary::Matches {
            count: 3,
            current: Some(1)
        }
    );
    let hits: Vec<_> = find.view().hits().collect();
    assert!(hits[0].current);
    assert_eq!(&HARBOR_NOTES.text[hits[1].range.clone()], "tide");
    let offset = hits[1].range.start;
    let select = hits[1].select.clone();
    assert_eq!(find.activate(select).expect("result").reveal, Some(offset));

    let hide = find.view().hide_results().expect("hide results");
    assert_eq!(
        find.activate(hide).expect("quick").focus,
        Some(Focus::QuickQuery)
    );
    assert!(find.view().hide_results().is_none());
    // Escape closes Find from either surface and leaves the text in place.
    let results = find.view().results().expect("results again");
    find.activate(results).expect("open results");
    let anchor = find.view().anchor();
    let escape = find.view().escape().expect("escape results");
    let effect = find.activate(escape).expect("return");
    assert_eq!((effect.focus, effect.reveal), (Some(Focus::Reading), None));
    assert_eq!(find.view().anchor(), anchor);
    assert_eq!(find.view().surface(), Surface::Closed);
    assert_eq!(find.view().hits().count(), 0);
    assert_eq!(find.view().text(), HARBOR_NOTES.text);

    let open = find.view().open_from_more();
    find.activate(open).expect("open from More");
    let close = find.view().close().expect("explicit close");
    assert_eq!(
        find.activate(close).expect("return").focus,
        Some(Focus::More)
    );
}

#[test]
fn unicode_queries_keep_source_ranges_and_bound_input() {
    let mut find = Finder::new(Document {
        text: "İ i maÑana 明日",
        outline: &[],
    });
    let open = find.view().open_from_reading();
    find.activate(open).expect("open");
    let target = find.view().target();

    assert!(find.set_query(&target, "i"));
    let ranges: Vec<_> = find.view().hits().map(|hit| hit.range).collect();
    assert_eq!(ranges, vec![3..4]);

    assert!(find.set_query(&target, "i\u{307}"));
    assert_eq!(
        find.view().hits().next().expect("expanded mapping").range,
        0..2
    );

    assert!(find.set_query(&target, "MAÑANA"));
    assert_eq!(
        find.view().hits().next().expect("accented match").range,
        5..12
    );
    assert!(find.set_query(&target, "明日\nignored"));
    assert_eq!(find.view().query(), "明日");
    assert_eq!(
        find.view().hits().next().expect("Japanese match").range,
        13..19
    );

    let oversized = format!("{}明日", "x".repeat(QUERY_BYTES - 1));
    assert!(find.set_query(&target, &oversized));
    assert_eq!(find.view().query().len(), QUERY_BYTES - 1);
    assert_eq!(find.view().summary(), Summary::NoMatches);
    assert!(find.view().next().is_none());
    assert!(find.view().previous().is_none());
    assert!(find.set_query(&target, "  "));
    assert_eq!(find.view().summary(), Summary::Empty);
}

#[test]
fn reading_anchors_survive_find_and_retired_targets_cannot_jump() {
    let mut find = Finder::new(HARBOR_NOTES);
    let open = find.view().open_from_reading();
    find.activate(open).expect("open");
    let target = find.view().target();
    let outline = find.view().outline().next().expect("heading");
    assert_eq!(outline.landmark.offset, 0);
    let older = find.begin_viewport_report();
    let newer = find.begin_viewport_report();
    assert!(!find.record_anchor(&older, 25));
    assert!(find.record_anchor(&newer, 40));
    assert!(!find.record_anchor(&older, 25));
    assert!(!find.record_anchor(&newer, 25));
    assert_eq!(find.view().anchor(), 40);
    let viewport = find.begin_viewport_report();
    assert_eq!(
        find.activate(outline.jump).expect("heading jump").reveal,
        Some(0)
    );
    assert!(!find.record_anchor(&viewport, 25));
    assert_eq!(find.view().anchor(), 0);
    assert!(find.set_query(&target, "tide"));

    let viewport = find.begin_viewport_report();
    let back = find.view().back().expect("back");
    assert_eq!(find.activate(back).expect("return").reveal, Some(40));
    assert!(!find.record_anchor(&viewport, 0));
    assert_eq!(find.view().anchor(), 40);
    assert!(find.set_query(&target, "harbor"));
    let next = find.view().next().expect("match");
    assert!(find.set_query(&target, "tide"));
    assert!(find.activate(next).is_none());
    let viewport = find.begin_viewport_report();
    let next = find.view().next().expect("match");
    let reveal = find
        .activate(next)
        .expect("reveal match")
        .reveal
        .expect("match offset");
    assert!(!find.record_anchor(&viewport, 25));
    assert_eq!(find.view().anchor(), reveal);
    let viewport = find.begin_viewport_report();
    assert!(find.record_anchor(&viewport, 25));
    assert!(find.set_query(&target, "harbor"));
    assert_eq!(find.view().query(), "harbor");
    let close = find.view().close().expect("close Find");
    assert_eq!(
        find.activate(close).expect("closed").focus,
        Some(Focus::Reading)
    );
    assert_eq!(find.view().anchor(), 25);
    let open = find.view().open_from_reading();
    find.activate(open).expect("reopen");
    let target = find.view().target();
    let viewport = find.begin_viewport_report();
    let next = find.view().next().expect("retained query match");
    find.bind(Document {
        text: "海\nPlain text",
        outline: &[Landmark {
            offset: 1,
            label: "Plain text",
            depth: 1,
        }],
    });
    let open = find.view().open_from_reading();
    find.activate(open).expect("open another document");
    assert!(find.view().outline().next().is_none());
    assert!(!find.record_anchor(&viewport, 0));
    let viewport = find.begin_viewport_report();
    assert!(!find.record_anchor(&viewport, 1));
    assert!(!find.record_anchor(&viewport, 0));
    assert!(!find.set_query(&target, "late query"));
    assert!(find.activate(next).is_none());
    assert_eq!(find.view().anchor(), 0);
    assert_eq!(find.view().text(), "海\nPlain text");
}

#[test]
fn partial_results_distinguish_hit_limits_from_no_matches() {
    let mut find = Finder::new(Document {
        text: concat!(
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "aaaaaaaaaa",
            "a"
        ),
        outline: &[],
    });
    let open = find.view().open_from_reading();
    find.activate(open).expect("open");
    let target = find.view().target();
    assert!(find.set_query(&target, "a"));
    assert_eq!(find.view().hits().count(), 80);
    assert!(find.view().partial());

    assert!(find.set_query(&target, "aa"));
    assert_eq!(find.view().hits().count(), 40);
    assert!(!find.view().partial());
    find.bind(Document {
        text: str::from_utf8(&[b'a'; 40_000]).expect("ASCII fixture"),
        outline: &[],
    });
    let open = find.view().open_from_reading();
    find.activate(open).expect("open");
    let target = find.view().target();
    assert!(find.set_query(&target, "a"));
    assert_eq!(find.view().hits().count(), 80);
    assert!(find.view().partial());
    assert!(find.set_query(&target, "終"));
    assert_eq!(find.view().summary(), Summary::NoMatches);
    assert!(find.view().partial());
    assert_eq!(
        find.view().summary().label(true),
        "No matches in the searched portion"
    );
}
