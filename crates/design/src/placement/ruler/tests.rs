use super::*;

const FREE: Bounds = Bounds {
    left: 700.,
    right: 800.,
    top: 71.,
    bottom: 271.,
};

fn layout(bounds: Bounds, depths: &[usize]) -> Option<Ruler> {
    fit(bounds, true, depths, |&d| d)
}

#[test]
fn automatic_requires_scroll_headings_and_free_space() {
    assert!(fit(FREE, false, &[1, 2], |&d| d).is_none());
    for depths in [&[][..], &[1], &[0, 1], &[1, 7]] {
        assert!(layout(FREE, depths).is_none());
    }
    for bounds in [
        Bounds {
            bottom: 118.99,
            ..FREE
        },
        Bounds {
            left: 754.01,
            ..FREE
        },
        Bounds {
            right: f32::NAN,
            ..FREE
        },
        Bounds {
            bottom: f32::INFINITY,
            ..FREE
        },
    ] {
        assert!(layout(bounds, &[1, 2]).is_none());
    }
}

#[test]
fn centered_in_supplied_space_with_one_right_margin() {
    let ruler = layout(FREE, &[1, 2, 3, 4, 5, 6]).expect("six headings");
    assert_eq!(
        ruler.bounds(),
        Bounds {
            left: 754.,
            right: 790.,
            top: 135.,
            bottom: 207.,
        }
    );
    let active = ruler.active(2);
    assert_eq!(active, Some(2));
    assert_eq!(ruler.active(6), None);
    for (i, width) in [24., 17., 11., 7., 6., 5.].into_iter().enumerate() {
        let stroke = ruler.strokes()[i];
        assert_eq!(stroke.index, i);
        assert_eq!(stroke.width, width);
        assert_eq!(stroke.left + width, 785.);
        assert_eq!(stroke.top, 146. + 10. * i as f32);
        assert_eq!(stroke.height(active), if i == 2 { 3. } else { 2. });
    }
    assert_eq!(ruler.nearest(135.), Some(0));
    assert_eq!(ruler.nearest(151.), Some(0));
    assert_eq!(ruler.nearest(151.1), Some(1));
    assert_eq!(ruler.nearest(207.), Some(5));
    assert_eq!(ruler.nearest(208.), None);
    assert_eq!(ruler.nearest(f32::NAN), None);
}

#[test]
fn compact_preserves_ends_and_samples_shallow_levels_first() {
    let compact = Bounds {
        left: 754.,
        bottom: 119.,
        ..FREE
    };
    let ruler = layout(compact, &[6, 2, 3, 2, 1, 2, 4, 2, 1, 6]).expect("exact fit");
    assert_eq!(ruler.bounds().top, compact.top);
    assert_eq!(ruler.bounds().bottom, compact.bottom);
    let indices: Vec<_> = ruler.strokes().iter().map(|s| s.index).collect();
    assert_eq!(indices, [0, 3, 4, 7, 8, 9]);
    assert_eq!(ruler.active(6), Some(4));
    assert_eq!(ruler.nearest(ruler.strokes()[3].top), Some(7));
    assert_eq!(ruler.nearest(119.), Some(9));
    for pair in ruler.strokes().windows(2) {
        assert!(pair[1].top - pair[0].top >= 5.);
    }
}

#[test]
fn dense_outline_uses_structural_span_and_bounded_storage() {
    let headings = vec![2; 100_000];
    let ruler = layout(FREE, &headings).expect("dense outline");
    assert_eq!(ruler.bounds().top, 93.);
    assert_eq!(ruler.strokes().len(), 24);
    assert_eq!(ruler.nearest(104.), Some(0));
    assert_eq!(ruler.nearest(238.), Some(99_999));

    let tall = Bounds {
        bottom: 1_000_000.,
        ..FREE
    };
    let ruler = layout(tall, &headings).expect("tall pane");
    assert_eq!(ruler.strokes().len(), MAX_STROKES);
    assert_eq!(ruler.active(99_999), Some(99_999));
}
