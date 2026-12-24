//! Built-in table samples with no file recognition or disk access.
use crate::presentation::{Model, PaneView, Presenter};
use crate::surface::{
    ContentKey, Display, Shown, SurfaceKey,
    table::{Dialect, GridState, Table, TableError},
};
use crate::window::{Screen, WindowSessions};
use pell_actions::OpenId;

pub const COMMA: Dialect = Dialect {
    delimiter: b',',
    quote: Some(b'"'),
};

pub fn example() -> GridState<'static> {
    synthetic(
        b"City,Region,Notes\r\nRibe,South,\"First\nSecond\"\nOslo,\n\"York\"!,North,",
        COMMA,
    )
    .expect("valid synthetic table")
}

pub fn synthetic(bytes: &[u8], dialect: Dialect) -> Result<GridState<'_>, TableError> {
    let key = SurfaceKey {
        open: OpenId::new(),
        content: ContentKey::Custom(0),
        display: Display::Table,
        settings: 0,
        generation: 0,
    };
    GridState::new(key, 0, dialect, bytes)
}

const SMALL: &str = "Plant,Pot,Count
Basil,Clay,8
Mint,Stone,3
Thyme,Clay,5
Dill,Steel,4
Sage,Stone,7
Parsley,Clay,6
Chives,Steel,2
Fennel,Clay,9
Oregano,Stone,4
Rosemary,Steel,1";

const LARGE: &str = r#"Batch,Plant,Variety,Greenhouse,Bench,Containers,Potting mix,Light exposure,Watering schedule,Notes
0001,Basil,Sweet,East wing,A1,24,Compost,Full sun,Every morning,"Thin, then repot"
0002,Mint,Apple,East wing,A2,12,Loam,Partial shade,Every morning,"Label ""Apple"""
0003,Thyme,Lemon,East wing,A3,18,Sandy loam,Full sun,Weekly,"Trim tips
Keep cuttings"
0004,Dill,Bouquet,East wing,A4,16,Compost,Full sun,Alternate days,
0005,Sage,Purple,East wing,A5,20,Sandy loam,Full sun,Weekly
0006,Parsley,Curly,East wing,A6,10,Loam,Partial shade,Every morning,Second sowing
0007,Chives,Garlic,East wing,B1,14,Compost,Full sun,Alternate days,Divide clumps
0008,Fennel,Bronze,East wing,B2,8,Loam,Full sun,Alternate days,Use deep pots
0009,Oregano,Greek,East wing,B3,15,Sandy loam,Full sun,Weekly,Check drainage
0010,Rosemary,Trailing,East wing,B4,9,Grit blend,Full sun,Weekly,Rooted cuttings
0011,Lavender,French,East wing,B5,12,Grit blend,Full sun,Weekly,Space apart
0012,Sorrel,Red vein,East wing,B6,16,Compost,Partial shade,Every morning,Harvest young
0013,Tomato,Sun gold,South house,A1,36,Compost,Full sun,Twice daily,Add tall stakes
0014,Tomato,Red pear,South house,A2,30,Compost,Full sun,Twice daily,Tie new growth
0015,Pepper,Sweet bell,South house,A3,24,Loam,Full sun,Every morning,First buds
0016,Pepper,Cherry,South house,A4,18,Loam,Full sun,Every morning,Turn trays
0017,Cucumber,Lemon,South house,A5,12,Compost,Full sun,Twice daily,Train on mesh
0018,Cucumber,Market,South house,A6,14,Compost,Full sun,Twice daily,Check tendrils
0019,Squash,Acorn,South house,B1,10,Loam,Full sun,Every morning,Move outside soon
0020,Squash,Buttercup,South house,B2,8,Loam,Full sun,Every morning,Allow extra space
0021,Melon,Honeydew,South house,B3,6,Compost,Full sun,Every morning,Support fruit
0022,Melon,Canary,South house,B4,9,Compost,Full sun,Every morning,Install slings
0023,Okra,Emerald,South house,B5,12,Loam,Full sun,Alternate days,Keep warm
0024,Eggplant,Black pearl,South house,B6,15,Loam,Full sun,Every morning,Watch for flowers
0025,Lettuce,Butterhead,North annex,A1,48,Compost,Partial shade,Every morning,Thin seedlings
0026,Lettuce,Oak leaf,North annex,A2,32,Compost,Partial shade,Every morning,Ready to pick
0027,Kale,Curly,North annex,A3,24,Loam,Full sun,Alternate days,Check lower leaves
0028,Kale,Tuscan,North annex,A4,18,Loam,Full sun,Alternate days,Harden off
0029,Chard,Rainbow,North annex,A5,22,Compost,Partial shade,Every morning,Keep mixed colors
0030,Chard,Ruby,North annex,A6,16,Compost,Partial shade,Every morning,Pick outer leaves
0031,Spinach,Savoy,North annex,B1,28,Loam,Partial shade,Every morning,Second harvest
0032,Mustard,Red giant,North annex,B2,20,Loam,Partial shade,Every morning,Trim flower stalks
0033,Radish,French breakfast,North annex,B3,36,Sandy loam,Full sun,Every morning,Check roots
0034,Beet,Golden,North annex,B4,24,Sandy loam,Full sun,Alternate days,Thin to singles
0035,Carrot,Little finger,North annex,B5,30,Sandy loam,Full sun,Alternate days,Deep trays
0036,Turnip,Snowball,North annex,B6,18,Loam,Full sun,Alternate days,Next harvest
0037,Marigold,Lemon drop,West pavilion,A1,24,Loam,Full sun,Alternate days,Remove spent blooms
0038,Zinnia,Coral,West pavilion,A2,18,Compost,Full sun,Every morning,Pinch tips
0039,Cosmos,White,West pavilion,A3,15,Sandy loam,Full sun,Alternate days,Add supports
0040,Aster,Blue star,West pavilion,A4,12,Loam,Full sun,Every morning,Early buds
0041,Pansy,Velvet,West pavilion,A5,36,Compost,Partial shade,Every morning,Window boxes
0042,Viola,Sunrise,West pavilion,A6,30,Compost,Partial shade,Every morning,Border planting
0043,Petunia,Plum,West pavilion,B1,24,Compost,Full sun,Twice daily,Hanging baskets
0044,Salvia,Scarlet,West pavilion,B2,16,Loam,Full sun,Alternate days,Group by height
0045,Poppy,Shirley,West pavilion,B3,20,Sandy loam,Full sun,Weekly,Save seed heads
0046,Daisy,Shasta,West pavilion,B4,14,Loam,Full sun,Alternate days,Divide in autumn
0047,Sunflower,Dwarf,West pavilion,B5,12,Compost,Full sun,Every morning,Rotate pots
0048,Snapdragon,Peach,West pavilion,B6,18,Loam,Full sun,Every morning,Last tray"#;

pub fn small() -> GridState<'static> {
    synthetic(SMALL.as_bytes(), COMMA).expect("valid potted herb sample")
}

pub fn large() -> GridState<'static> {
    synthetic(LARGE.as_bytes(), COMMA).expect("valid greenhouse sample")
}

pub fn small_session() -> WindowSessions {
    sample_session(SMALL)
}

pub fn large_session() -> WindowSessions {
    sample_session(LARGE)
}

fn sample_session(text: &'static str) -> WindowSessions {
    let body = text.strip_prefix('\u{feff}').unwrap_or(text);
    let prefix = &text.as_bytes()[..text.len() - body.len()];
    let mut presenter = Presenter::admit_copy(prefix, body.to_owned(), body)
        .expect("built-in sample fits the editing limit");
    let Model::Editor(editor) = &mut presenter.0 else {
        unreachable!("admitted copy is an editor")
    };
    // Each sample has one pane. The window supplies its OpenId on projection.
    let content = ContentKey::Session(editor.session.actions.snapshot());
    let table = Table::new(0, content, text.as_bytes().into(), COMMA).expect("valid table sample");
    editor.pane.table = Some(Box::new(table));
    editor.pane.opened = Some(Shown {
        display: Display::Table,
        offered: &[Display::Table, Display::Text],
        ..Shown::text(None)
    });
    editor.pane.active = None;
    editor.pane.view = PaneView::TABLE;
    WindowSessions::new(Screen::Example(presenter))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::{Content, Control};
    use crate::surface::table::{Accepted, CellKind, TABLE_JOB_TEST};
    use crate::tool::Tool;

    fn history(p: &Presenter) -> [Control; 2] {
        let view = p.present();
        let Content::Source { redo, .. } = view.content else {
            panic!("table source")
        };
        [view.undo, redo]
    }

    #[test]
    fn sample_windows_open_the_same_bytes_without_a_path() {
        for (window, text) in [(small_session(), SMALL), (large_session(), LARGE)] {
            let id = window.active_id().expect("sample tab");
            let screen = window.active().expect("sample");
            assert!(screen.path().is_none());
            let Screen::Example(p) = screen else {
                panic!("editor")
            };
            assert_eq!(p.draft().expect("sample bytes").text(), text);
            let grid = p.table(id).expect("initial index");
            assert_eq!(grid.index_key().open, id);
            assert!(history(p).iter().all(|c| c.activation.is_none()));
        }
    }

    #[test]
    fn sample_move_and_toolbar_history_rebuild_the_same_tab() {
        let _guard = TABLE_JOB_TEST.lock().expect("exclusive slots");
        let original = "\u{feff}a,b\r\n1,2\n3,4";
        let moved = "\u{feff}3,4\r\na,b\n1,2";
        let mut window = sample_session(original);
        let id = window.active_id().expect("sample tab");
        let Some(Screen::Example(p)) = window.active_mut() else {
            panic!("editor")
        };
        let mut grid = p.table_mut(id).expect("initial index");
        grid.set_selected(Some((2, 0)));
        let key = grid.surface_key();
        let target = window.capture_table_move(key).expect("capture");
        let work = window.start_table_move(target, 0).expect("move");
        assert_eq!(
            window.deliver_table_move(work.run(|| false).expect("plan")),
            Ok(true)
        );

        let mut outdated = None;
        for (step, (expected, enabled)) in [
            (moved, Tool::Undo),
            (original, Tool::Redo),
            (moved, Tool::Undo),
        ]
        .into_iter()
        .enumerate()
        {
            let reply = window
                .table_work()
                .expect("capture")
                .expect("rebuild")
                .execute();
            assert_eq!(window.deliver_table(reply), Accepted::Visible);
            let Some(Screen::Example(p)) = window.active_mut() else {
                panic!("editor")
            };
            assert_eq!(p.draft().expect("sample bytes").text(), expected);
            // Replay the first Undo, even once a fresh Undo is available.
            if let Some(intent) = outdated {
                p.activate(intent);
                assert_eq!(p.draft().expect("sample bytes").text(), expected);
            }
            assert!(p.table(id).is_some());
            let controls = history(p);
            assert_eq!(
                controls.each_ref().map(|c| c.tool),
                [Some(Tool::Undo), Some(Tool::Redo)]
            );
            for control in controls {
                assert_eq!(control.activation.is_some(), control.tool == Some(enabled));
                if step < 2
                    && let Some(intent) = control.activation
                {
                    p.activate(intent);
                    outdated.get_or_insert(intent);
                }
            }
        }
    }

    #[test]
    fn small_has_ten_rows_below_the_header() {
        let grid = small();
        assert_eq!((grid.index().records(), grid.index().columns()), (11, 3));
        let window = grid.width_sample(grid.surface_key()).expect("herbs");
        assert_eq!(window.cell(0, 0).expect("header").value, "Plant");
        assert_eq!(window.cell(10, 2).expect("last count").value, "1");
    }

    #[test]
    fn large_preserves_csv_values_and_reaches_the_last_tray() {
        let grid = large();
        assert_eq!((grid.index().records(), grid.index().columns()), (49, 10));
        let window = grid.width_sample(grid.surface_key()).expect("greenhouse");
        let note = |row| window.cell(row, 9).expect("notes column");
        assert_eq!(window.cell(1, 0).expect("first batch").value, "0001");
        assert_eq!(note(0).value, "Notes");
        assert_eq!(note(1).value, "Thin, then repot");
        assert_eq!(note(2).value, "Label \"Apple\"");
        assert_eq!(note(3).value, "Trim tips\nKeep cuttings");
        assert_eq!(note(4).kind, CellKind::Empty);
        assert_eq!(note(5).kind, CellKind::Missing);
        assert_eq!(note(48).value, "Last tray");
    }
}
