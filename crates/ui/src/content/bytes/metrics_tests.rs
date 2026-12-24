use super::*;

fn full_page() -> Inspection {
    use pell_views::presentation::{SourcePage, SourceSpan};
    let mut session = Inspection::new(|_| {
        Ok(SourcePage {
            offset: 0,
            spans: vec![SourceSpan::Raw(vec![255; 8192])],
            editable: None,
            more: false,
        })
    });
    let response = session.take_read().expect("page").execute();
    assert!(session.deliver(response));
    session
}

impl ByteMetrics {
    pub(crate) fn fixture(open: pell_views::operations::OpenId, width: Pixels) -> Self {
        let session = full_page();
        let key = LayoutKey {
            surface: session.surface_key(open).expect("page"),
            pane: px(420.),
            scale: 2.,
        };
        let metrics = Self::default();
        metrics
            .layout(&session, key, |_| Arc::default())
            .expect("layout");
        assert!(metrics.grow(key, width));
        metrics
    }

    pub(crate) fn width(&self) -> Option<Pixels> {
        self.0.get().map(|layout| layout.width)
    }
}

#[test]
fn jumps_only_measure_the_visible_window_and_keep_the_widest_row() {
    let sessions = WindowSessions::new(Screen::Inspection(full_page()));
    let Some(Screen::Inspection(session)) = sessions.active() else {
        panic!("inspection")
    };
    let key = LayoutKey {
        surface: crate::content::active_key(&sessions).expect("key"),
        pane: px(420.),
        scale: 1.25,
    };
    let metrics = ByteMetrics::default();
    let requests = Cell::new(0);
    let layout = metrics
        .layout(session, key, |_| {
            requests.set(requests.get() + 1);
            Arc::default()
        })
        .expect("layout");
    assert_eq!(layout.count, 1024);
    assert_eq!(requests.get(), 1);
    let page = Page {
        ticket: session.page_id(),
        layout,
        text: "Text",
        raw: None,
        prepared: Rc::default(),
    };
    let viewport = Bounds::from_corners(point(px(0.), px(0.)), point(px(420.), HEIGHT * 4.));
    let frame = |first: usize| {
        let mut canvas = viewport;
        canvas.origin.y = -HEIGHT * first as f32;
        Frame::new(viewport, canvas, viewport)
    };
    for (first, expected, width, max, grew) in [
        (0, 5, 400., 400., true),
        (1020, 5, 550., 550., true),
        (517, 6, 460., 550., false),
        (0, 5, 400., 550., false),
    ] {
        requests.set(0);
        let prepared = page
            .prepare(&sessions, &metrics, frame(first), key.scale, |_| {
                requests.set(requests.get() + 1);
                Arc::new(LineLayout {
                    width: px(width),
                    ..Default::default()
                })
            })
            .expect("visible");
        assert_eq!(prepared.grew, grew);
        assert_eq!(prepared.visible, first..first + 4);
        assert_eq!(prepared.rows.len(), expected);
        assert_eq!(requests.get(), expected * 2);
        for i in prepared.visible.clone() {
            assert_eq!(prepared.row(i).offset, (i * 8) as u64);
            assert_eq!(prepared.row(i).body, "FF FF FF FF FF FF FF FF");
        }
        assert_eq!(metrics.width(), Some(layout.gutter + px(max)));
    }
    let cached = metrics
        .layout(session, key, |_| panic!("already counted"))
        .expect("cached");
    assert_eq!(cached.width, layout.gutter + px(550.));
    let resized = LayoutKey {
        pane: px(440.),
        ..key
    };
    let resized_layout = metrics
        .layout(session, resized, |_| Arc::default())
        .expect("resize");
    assert_eq!(resized_layout.width, cached.width);
    assert!(!metrics.grow(key, px(1200.)));
    assert!(
        page.prepare(&sessions, &metrics, frame(0), key.scale, |_| panic!(
            "stale width"
        ))
        .is_none()
    );
    let scaled = LayoutKey {
        scale: 2.,
        ..resized
    };
    let scaled_layout = metrics
        .layout(session, scaled, |_| Arc::default())
        .expect("scale");
    assert_eq!(scaled_layout.width, scaled_layout.gutter);
    assert!(!metrics.grow(resized, px(1200.)));
    let replacement = full_page();
    assert!(
        metrics
            .layout(&replacement, scaled, |_| panic!("obsolete page"))
            .is_none()
    );
    metrics.clear();
    assert!(!metrics.grow(scaled, px(1200.)));
}

#[test]
fn compact_gutter_fits_a_wide_earlier_offset_before_a_narrow_last_offset() {
    use gpui::{FontId, GlyphId, ShapedGlyph, ShapedRun};
    use pell_views::{
        operations::OpenId,
        presentation::{SourcePage, SourceSpan},
    };

    // At eight bytes per row these offsets run from 888 through 1112.
    let mut session = Inspection::new(|_| {
        Ok(SourcePage {
            offset: 888,
            spans: vec![SourceSpan::Raw(vec![255; 225])],
            editable: None,
            more: false,
        })
    });
    let response = session.take_read().expect("page").execute();
    assert!(session.deliver(response));
    let key = LayoutKey {
        surface: session.surface_key(OpenId::new()).expect("key"),
        pane: px(420.),
        scale: 1.25,
    };
    for wide in [5., 12.] {
        let measure = |text: &str| {
            let mut width = px(0.);
            let glyphs = text
                .bytes()
                .enumerate()
                .map(|(index, byte)| {
                    let position = point(width, px(0.));
                    width += px(if byte == b'8' { wide } else { 5. });
                    ShapedGlyph {
                        id: GlyphId(byte.into()),
                        position,
                        index,
                        is_emoji: false,
                    }
                })
                .collect();
            Arc::new(LineLayout {
                len: text.len(),
                width,
                runs: vec![ShapedRun {
                    font_id: FontId(0),
                    glyphs,
                }],
                ..Default::default()
            })
        };
        let layout = ByteMetrics::default()
            .layout(&session, key, measure)
            .expect("layout");
        assert_eq!((layout.columns, layout.count), (8, 29));
        assert_eq!(layout.gutter, GAP + px(4. * wide));
        assert!(layout.gutter - GAP >= measure("888").width);
        assert!(layout.gutter - GAP >= measure("1112").width);
    }
}
