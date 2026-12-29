use super::*;

#[test]
fn repeated_search_projections_prepare_each_row_once_per_installation() {
    const REAL_ROWS: usize = 7;
    for count in [REAL_ROWS, 100] {
        let mut catalog = Catalog::project(Settings::default(), Access::Editable, false, true);
        // Keep real choices, switches and bindings in the workload. Pad with
        // uniquely identified passive rows to exercise the full search scan.
        let group = &mut catalog.pages[0].groups[0];
        static IDS: std::sync::LazyLock<Vec<String>> =
            std::sync::LazyLock::new(|| (REAL_ROWS..100).map(|i| format!("sample-{i}")).collect());
        for id in IDS.iter().take(count - REAL_ROWS) {
            let mut row = group.rows[0].clone();
            row.id = RowId(id);
            row.control = Control::Description {
                text: "Sample",
                action: None,
            };
            group.rows.push(row);
        }
        PREPARATIONS.set(0);
        PROJECTIONS.set(0);
        let mut panel = Panel::new(catalog);
        for query in ["a", "ap", "app", "appearance"] {
            let offer = panel.present().offer(Target::Search).expect("search");
            assert_eq!(
                panel.dispatch(&offer, Event::Search(query.into())),
                Some(Effect::ScrollToTop)
            );
            for _ in 0..10 {
                assert!(panel.present().count >= count - 3);
            }
        }
        assert_eq!(PROJECTIONS.get(), 48);
        assert_eq!(PREPARATIONS.get(), count);
        panel.replace(Catalog::project(
            Settings::default(),
            Access::Editable,
            false,
            true,
        ));
        assert_eq!(PREPARATIONS.get(), count + REAL_ROWS);
        assert_eq!(panel.present().count, 4);
    }
}
