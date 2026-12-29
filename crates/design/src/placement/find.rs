//! Find floats over the document in logical client pixels. Only reveal needs
//! to account for the overlay. The document's measure and insets stay intact.
use super::{GROUP, TOP, browser::Area, header, panels::Bounds, shell::GAP};
use crate::{CONTROL_HEIGHT, ISLAND_INSET};

#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub client: (f32, f32),
    /// Document bounds after docking Files.
    pub pane: Bounds,
    /// Lower edge of the caption and header controls.
    pub header_bottom: f32,
    /// Usable and preferred widths of the complete search face.
    pub query_min: f32,
    pub query_preferred: f32,
    pub query_height: f32,
    /// Unwrapped localized Source or cell count, including any hidden-row
    /// total even at zero hits. Only an empty query omits the status.
    pub status_width: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Entire overlay, including padding and any second row.
    pub reveal_exclusion: Area,
    pub query: Area,
    pub status: Option<Area>,
    pub previous: Area,
    pub next: Area,
    pub close: Area,
}

/// Measure the full status height once at its assigned width. Return None
/// when even the minimum complete overlay cannot fit without clipping.
pub fn place(input: Input, status_height: impl FnOnce(f32) -> f32) -> Option<Placement> {
    let edge = header(input.client.0).edge;
    let top = input.header_bottom.max(TOP + GROUP) + edge;
    let available = input.pane.width() - 2. * (edge + ISLAND_INSET);
    let buttons = 3. * (CONTROL_HEIGHT + GAP);
    let room = available - buttons;
    if room < input.query_min {
        return None;
    }

    let mut row = input.query_height.max(CONTROL_HEIGHT);
    let mut query_room = room;
    let mut second_row = 0.;
    let right = input.pane.end - edge - ISLAND_INSET;
    let row_top = top + ISLAND_INSET;
    let status = input.status_width.map(|width| {
        let remaining = room - (GAP + width);
        if remaining >= input.query_min {
            let height = status_height(width);
            row = row.max(height);
            query_room = remaining;
            Area {
                left: right - buttons - width,
                top: row_top + (row - height) / 2.,
                width,
                height,
            }
        } else {
            let height = status_height(available);
            second_row = GAP + height;
            Area {
                left: right - available,
                top: row_top + row + GAP,
                width: available,
                height,
            }
        }
    });
    let total = 2. * ISLAND_INSET + row + second_row;
    if top + total > input.client.1 - edge {
        return None;
    }

    let query_width = if second_row > 0. {
        query_room
    } else {
        input.query_preferred.max(input.query_min).min(query_room)
    };
    let left = right - available + (query_room - query_width);
    let width = right - left;
    let face = |left, width, height| Area {
        left,
        top: row_top + (row - height) / 2.,
        width,
        height,
    };
    let button = |index: f32| {
        face(
            right - CONTROL_HEIGHT - index * (CONTROL_HEIGHT + GAP),
            CONTROL_HEIGHT,
            CONTROL_HEIGHT,
        )
    };
    let query = face(left, query_width, input.query_height);
    Some(Placement {
        reveal_exclusion: Area {
            left: left - ISLAND_INSET,
            top,
            width: width + 2. * ISLAND_INSET,
            height: total,
        },
        query,
        status,
        previous: button(2.),
        next: button(1.),
        close: button(0.),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::{browser, document};

    fn input(width: f32) -> Input {
        let files = browser::place((width, 720.), 0., browser::DEFAULT_WIDTH);
        let search = files
            .contents(browser::LocationRow::Hidden, false)
            .search
            .field;
        Input {
            client: (width, 720.),
            pane: Bounds {
                start: 0.,
                end: width,
            },
            header_bottom: TOP + GROUP,
            query_min: 140.,
            query_preferred: search.width,
            query_height: search.height,
            status_width: None,
        }
    }

    fn check_targets(fit: Placement) {
        let bounds = fit.reveal_exclusion;
        let mut faces = vec![fit.query, fit.previous, fit.next, fit.close];
        faces.extend(fit.status);
        assert!(fit.query.right() <= fit.previous.left);
        assert_eq!(fit.previous.right() + GAP, fit.next.left);
        assert_eq!(fit.next.right() + GAP, fit.close.left);
        for button in [fit.previous, fit.next, fit.close] {
            assert_eq!(
                (button.width, button.height),
                (CONTROL_HEIGHT, CONTROL_HEIGHT)
            );
            assert_eq!(
                button.top + button.height / 2.,
                fit.query.top + fit.query.height / 2.
            );
        }
        for (i, a) in faces.iter().enumerate() {
            assert!(a.left >= bounds.left && a.right() <= bounds.right());
            assert!(a.top >= bounds.top && a.bottom() <= bounds.bottom());
            for b in &faces[..i] {
                assert!(
                    a.right() <= b.left
                        || b.right() <= a.left
                        || a.bottom() <= b.top
                        || b.bottom() <= a.top
                );
            }
        }
    }

    #[test]
    fn inline_at_exact_fit_then_full_second_row() {
        let mut request = input(430.);
        // 430 minus two 4 px edges, two island insets, three buttons and four gaps.
        request.status_width = Some(184.);
        let exact = place(request, |width| {
            assert_eq!(width, 184.);
            16.
        })
        .expect("exact fit");
        assert_eq!(exact.query.width, request.query_min);
        let status = exact.status.expect("count");
        assert_eq!(status.left, exact.query.right() + GAP);
        assert_eq!(status.right() + GAP, exact.previous.left);
        check_targets(exact);

        request.client.0 -= 0.25;
        request.pane.end -= 0.25;
        let narrow = place(request, |width| {
            assert_eq!(width, 415.75);
            16.
        })
        .expect("second row");
        let status = narrow.status.expect("count");
        assert_eq!(status.left, narrow.query.left);
        assert_eq!(status.right(), narrow.close.right());
        assert_eq!(status.top, narrow.query.bottom() + GAP);
        check_targets(narrow);
    }

    #[test]
    fn next_width_above_exact_fit_preserves_query_minimum() {
        let mut request = input(430.);
        request.status_width = Some(184_f32.next_up());
        let fit = place(request, |_| 16.).expect("second row");
        assert!(fit.query.width >= request.query_min);
        let status = fit.status.expect("count");
        assert_eq!(status.top, fit.query.bottom() + GAP);
        assert_eq!(status.width, 416.);
        check_targets(fit);
    }

    #[test]
    fn empty_query_and_zero_hits_use_distinct_measurements() {
        let mut request = input(430.);
        let empty = place(request, |_| unreachable!()).expect("query only");
        assert_eq!(empty.status, None);
        check_targets(empty);
        // Measured examples for No matches, alone and with the hidden-row total.
        request.status_width = Some(80.);
        let plain = place(request, |_| 16.).expect("no filter");
        assert_eq!(plain.status.expect("zero hits").width, 80.);
        assert_eq!(plain.reveal_exclusion.height, empty.reveal_exclusion.height);
        check_targets(plain);
        request.status_width = Some(240.);
        let filtered = place(request, |_| 16.).expect("filtered");
        assert!(
            filtered.status.expect("zero hits with hidden rows").top >= filtered.query.bottom()
        );
        check_targets(filtered);
    }

    #[test]
    fn wide_pane_keeps_preferred_query_and_clears_caption() {
        let mut request = input(1440.);
        request.header_bottom = 58.;
        request.status_width = Some(510.);
        let fit = place(request, |_| 32.).expect("wide inline count");
        assert_eq!(fit.query.width, request.query_preferred);
        assert_eq!(fit.status.expect("count").width, 510.);
        assert_eq!(fit.reveal_exclusion.right(), 1440. - header(1440.).edge);
        assert!(fit.reveal_exclusion.top >= request.header_bottom);
        assert_eq!(fit.reveal_exclusion.height, 32. + 2. * ISLAND_INSET);
        check_targets(fit);
    }

    #[test]
    fn docked_files_and_long_localized_status_at_double_zoom() {
        let mut request = input(800.);
        let files = browser::place(request.client, 0., browser::DEFAULT_WIDTH);
        assert!(files.docked);
        request.pane = files.pane;
        let insets = document(request.pane.width(), true, 0., 0., 0.).insets;
        // The host supplies measured text. Document zoom never scales the targets.
        request.status_width = Some(2. * 320.);
        let fit = place(request, |width| {
            assert_eq!(
                width,
                files.pane.width() - 2. * (header(800.).edge + ISLAND_INSET)
            );
            2. * 32.
        })
        .expect("wrapped count");
        let bounds = fit.reveal_exclusion;
        assert!(bounds.left >= files.panel.right());
        assert_eq!(
            bounds.bottom(),
            fit.status.expect("wrapped").bottom() + ISLAND_INSET
        );
        // The overlay can obscure text inside the normal reading measure.
        // Reveal must use its rectangle independently of scroll padding.
        assert!(bounds.left < files.pane.start + insets.side);
        assert!(bounds.bottom() > insets.start);
        assert_eq!(request.pane, files.pane);
        assert_eq!(
            document(request.pane.width(), true, 0., 0., 0.).insets,
            insets
        );
        check_targets(fit);

        request.client.1 = bounds.bottom() + header(800.).edge;
        assert_eq!(place(request, |_| 64.), Some(fit));
        request.client.1 -= 0.5;
        assert_eq!(place(request, |_| 64.), None);
        request.pane.start = request.pane.end - request.query_min;
        assert_eq!(place(request, |_| unreachable!()), None);
    }
}
