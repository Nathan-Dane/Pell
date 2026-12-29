use super::{CLEAR, EDGE, GAP, Insets};
use crate::ISLAND_INSET;

const STACK_GAP: f32 = 8.;
const BOTTOM: f32 = 8.;
const DOCUMENT_HEIGHT: f32 = 22.;
const SELECTION_HEIGHT: f32 = 26.;
const ROW_GAP: f32 = 1.;
const STATUS_PADDING: f32 = 2. * ISLAND_INSET;
const DOCUMENT_AFFORDANCE: f32 = 34.;
const CARD_WIDTH: f32 = 304.;
const CARD_GAP: f32 = 6.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusSide {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionKind {
    Text,
    Table,
}

impl SelectionKind {
    fn budget(self) -> f32 {
        match self {
            Self::Text => 224.,
            Self::Table => 304.,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusInput {
    pub side: StatusSide,
    /// Measured row width before fitting, excluding the shell padding.
    pub document_width: f32,
    /// Measured row width excluding the shell padding, if a selection is shown.
    pub selection_width: Option<f32>,
    /// Set when selection details are enabled, including when there is no selection.
    pub selection_kind: Option<SelectionKind>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowerInput {
    pub client_width: f32,
    pub left_inset: f32,
    pub right_inset: f32,
    /// Outer dimensions of the measured tools after choosing their density.
    /// A zero width denotes absent tools.
    pub tools_width: f32,
    pub tools_height: f32,
    pub status: Option<StatusInput>,
    pub sheet_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowerBounds {
    pub left: f32,
    /// Distance from the client bottom to the lower edge.
    pub bottom: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusLayout {
    pub shell: LowerBounds,
    pub document: LowerBounds,
    /// Width available to fit document items before anchoring the tools.
    pub document_width_limit: f32,
    /// Largest document row that leaves inline tools centered in the pane.
    /// Equals `document_width_limit` when the tools are absent or stacked.
    pub centered_width_limit: f32,
    /// The allocated row can be narrower than the measured selection details.
    pub selection: Option<LowerBounds>,
    pub stacked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LowerLayout {
    pub tools: Option<LowerBounds>,
    pub status: Option<StatusLayout>,
    /// Minimum space below a revealed editor row, measured from the client bottom.
    pub clearance: f32,
}

impl LowerLayout {
    /// Extend the scroll extent so the last editor row can reach the reveal area.
    pub fn apply_clearance(self, insets: &mut Insets) {
        insets.below = insets.below.max(self.clearance);
        insets.end = insets.end.max(insets.below);
    }
}

/// A card above the status, measured from the client's right and bottom edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusCard {
    pub right: f32,
    pub bottom: f32,
    pub width: f32,
    pub max_height: f32,
}

impl StatusCard {
    /// The shell's left edge is local to its pane. `top` is the first free
    /// pixel below the header and native captions.
    pub fn new(client: (f32, f32), pane_left: f32, shell: Option<LowerBounds>, top: f32) -> Self {
        let (width, height) = client;
        let (right, bottom) = shell.map_or((EDGE, EDGE), |shell| {
            (
                width - (pane_left + shell.left + shell.width),
                shell.bottom + shell.height + CARD_GAP,
            )
        });
        Self {
            right,
            bottom,
            width: CARD_WIDTH.min((width - right - EDGE).max(0.)),
            max_height: (height - bottom - top).max(0.),
        }
    }
}

/// Fit measured lower controls in the full client using finite, nonnegative
/// logical pixel dimensions. Pane panels reserve only horizontal space.
pub fn lower(input: LowerInput) -> LowerLayout {
    let left = (input.left_inset + EDGE).min(input.client_width);
    let right = (input.client_width - input.right_inset - EDGE).max(left);
    let width = right - left;
    let selection_kind = input
        .status
        .and_then(|status| status.selection_kind)
        .filter(|_| !input.sheet_open);
    let measured_tools = input.tools_width.min(width);
    let stacked = measured_tools > 0.
        && selection_kind.is_some_and(|kind| width - measured_tools - GAP < kind.budget());
    let tools_width = match input.status {
        Some(status) if !stacked => {
            let reserve = (status.document_width + STATUS_PADDING).min(DOCUMENT_AFFORDANCE);
            measured_tools.min((width - reserve - GAP).max(0.))
        }
        _ => measured_tools,
    };
    let centered = left + (width - tools_width) / 2.;
    let mut tools = (tools_width > 0.).then_some(LowerBounds {
        left: centered,
        bottom: BOTTOM,
        width: tools_width,
        height: input.tools_height,
    });

    let status = input.status.and_then(|status| {
        let gap = if tools.is_some() { GAP } else { 0. };
        let inline_width = (width - tools_width - gap).max(0.);
        let status_width_limit = if stacked { width } else { inline_width };
        if status_width_limit == 0. {
            return None;
        }
        let padding = ISLAND_INSET.min(status_width_limit / 2.);
        let document_width_limit = (status_width_limit - STATUS_PADDING).max(0.);
        let centered_width_limit = if stacked || tools.is_none() {
            document_width_limit
        } else {
            ((width - tools_width) / 2. - gap - STATUS_PADDING).clamp(0., document_width_limit)
        };
        let document_width = status.document_width.min(document_width_limit);
        let document_shell_width = document_width + 2. * padding;

        let (bottom, selection_width_limit) = match &mut tools {
            Some(tools) if stacked => (BOTTOM + tools.height + STACK_GAP, width),
            Some(tools) => {
                let occupied = document_shell_width + gap;
                let room = match status.side {
                    StatusSide::Left => {
                        tools.left = centered.max(left + occupied);
                        tools.left - left - gap
                    }
                    StatusSide::Right => {
                        tools.left = centered.min(right - occupied - tools_width);
                        right - (tools.left + tools_width) - gap
                    }
                };
                (BOTTOM, room.max(0.))
            }
            None => (BOTTOM, width),
        };
        let aligned_left = |row_width| match status.side {
            StatusSide::Left => left,
            StatusSide::Right => right - row_width,
        };
        let document = LowerBounds {
            left: aligned_left(document_shell_width) + padding,
            bottom: bottom + ISLAND_INSET,
            width: document_width,
            height: DOCUMENT_HEIGHT,
        };
        let selection = selection_kind
            .and(status.selection_width)
            .filter(|_| selection_width_limit > STATUS_PADDING)
            .map(|measured_width| {
                let width = measured_width.min(selection_width_limit - STATUS_PADDING);
                LowerBounds {
                    left: aligned_left(width + STATUS_PADDING) + ISLAND_INSET,
                    bottom: document.bottom + DOCUMENT_HEIGHT + ROW_GAP,
                    width,
                    height: SELECTION_HEIGHT,
                }
            });
        let shell_width = selection
            .map_or(document_shell_width, |row| row.width + STATUS_PADDING)
            .max(document_shell_width);
        Some(StatusLayout {
            shell: LowerBounds {
                left: aligned_left(shell_width),
                bottom,
                width: shell_width,
                height: DOCUMENT_HEIGHT
                    + STATUS_PADDING
                    + selection.map_or(0., |_| SELECTION_HEIGHT + ROW_GAP),
            },
            document,
            document_width_limit,
            centered_width_limit,
            selection,
            stacked,
        })
    });

    let top = |bounds: LowerBounds| bounds.bottom + bounds.height;
    let obstruction = tools
        .map_or(0., top)
        .max(status.map_or(0., |s| top(s.shell)));
    LowerLayout {
        tools,
        status,
        clearance: if obstruction > 0. {
            obstruction + CLEAR
        } else {
            0.
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(client_width: f32, side: StatusSide, kind: SelectionKind) -> LowerInput {
        LowerInput {
            client_width,
            left_inset: 0.,
            right_inset: 0.,
            tools_width: 180.5,
            tools_height: 40.,
            status: Some(StatusInput {
                side,
                document_width: 150.,
                selection_width: None,
                selection_kind: Some(kind),
            }),
            sheet_open: false,
        }
    }

    #[test]
    fn fractional_thresholds_choose_a_lane_before_selection() {
        for (kind, threshold) in [(SelectionKind::Text, 442.5), (SelectionKind::Table, 522.5)] {
            for (width, stacked) in [
                (threshold - 0.25, true),
                (threshold, false),
                (threshold + 0.25, false),
            ] {
                let mut input = input(width, StatusSide::Right, kind);
                let idle = lower(input);
                let status = idle.status.expect("fixture has room for status");
                assert_eq!(status.stacked, stacked);
                assert_eq!(status.shell.height, 28.);
                assert_eq!(status.shell.bottom, if stacked { 56. } else { 8. });
                assert_eq!(status.selection, None);

                for measured in [80., 900.] {
                    input
                        .status
                        .as_mut()
                        .expect("fixture configures status")
                        .selection_width = Some(measured);
                    let active = lower(input);
                    let selected = active.status.expect("fixture has room for status");
                    let row = selected.selection.expect("fixture shows selection details");
                    assert_eq!(active.tools, idle.tools);
                    assert_eq!(selected.document, status.document);
                    assert_eq!(selected.shell.bottom, status.shell.bottom);
                    assert_eq!(selected.shell.height, 55.);
                    assert_eq!(row.bottom, status.document.bottom + 23.);
                    assert_eq!(row.height, 26.);
                    assert_eq!(row.left + row.width, width - 17.);
                    assert!(row.width <= measured);
                    if !stacked {
                        let tools = active.tools.expect("fixture has room for tools");
                        assert!(tools.left + tools.width + 10. <= selected.shell.left);
                    }
                }
            }
        }
    }

    #[test]
    fn a_status_card_stays_above_the_status_and_below_the_header() {
        // The smallest window, then a 478 px pane beside a docked sidebar.
        for (pane_left, pane, stacked) in [(0., 430., true), (257., 478., false)] {
            let mut input = input(pane, StatusSide::Right, SelectionKind::Text);
            for selected in [None, Some(200.)] {
                input
                    .status
                    .as_mut()
                    .expect("fixture configures status")
                    .selection_width = selected;
                let status = lower(input).status.expect("fixture has room for status");
                assert_eq!(status.stacked, stacked);
                let shell = status.shell;
                let client = (pane_left + pane, 390.);
                let card = StatusCard::new(client, pane_left, Some(shell), 57.);
                assert_eq!((card.right, card.width), (14., 304.));
                assert_eq!(card.bottom, shell.bottom + shell.height + 6.);
                assert_eq!(card.bottom + card.max_height, 333.);
                assert!(card.max_height > 200.);
            }
        }
        let card = StatusCard::new((200., 40.), 0., None, 57.);
        assert_eq!((card.right, card.bottom), (14., 14.));
        assert_eq!((card.width, card.max_height), (172., 0.));
    }

    #[test]
    fn panel_insets_shift_tools_only_when_the_document_row_needs_space() {
        for (side, expected) in [(StatusSide::Left, 280.25), (StatusSide::Right, 191.75)] {
            let mut input = input(600.5, side, SelectionKind::Text);
            input.left_inset = 100.25;
            input.right_inset = 40.25;
            input.tools_width = 188.5;
            input
                .status
                .as_mut()
                .expect("fixture configures status")
                .selection_width = Some(600.);
            let layout = lower(input);
            let tools = layout.tools.expect("fixture has room for tools");
            let status = layout.status.expect("fixture has room for status");
            assert!(!status.stacked);
            assert_eq!(tools.left, expected);
            assert_eq!(
                status
                    .selection
                    .expect("fixture shows selection details")
                    .width,
                150.
            );
            match side {
                StatusSide::Left => assert_eq!(status.shell.left, 114.25),
                StatusSide::Right => assert_eq!(status.shell.left + status.shell.width, 546.25),
            }

            input.client_width += 200.;
            let wide = lower(input);
            assert_eq!(wide.tools.expect("fixture has room for tools").left, 336.);
            assert_eq!(
                wide.status
                    .expect("fixture has room for status")
                    .selection
                    .expect("fixture shows selection details")
                    .width,
                205.75
            );
        }
    }

    #[test]
    fn rows_within_the_centered_limit_never_move_the_tools() {
        for side in [StatusSide::Left, StatusSide::Right] {
            let mut input = input(760.5, side, SelectionKind::Text);
            input.left_inset = 100.25;
            input.right_inset = 40.25;
            input.tools_width = 74.;
            let mut place = |document_width| {
                input
                    .status
                    .as_mut()
                    .expect("fixture configures status")
                    .document_width = document_width;
                let layout = lower(input);
                (
                    layout.tools.expect("fixture has room for tools").left,
                    layout.status.expect("fixture has room for status"),
                )
            };
            let (centered, status) = place(40.);
            // The pane's center, not the client's.
            assert_eq!(centered + 37., (100.25 + 720.25) / 2.);
            let limit = status.centered_width_limit;
            assert_eq!(limit, 243.);
            assert_eq!(place(limit).0, centered);
            assert_eq!((place(limit + 1.).0 - centered).abs(), 1.);
        }

        let stacked = lower(input(430., StatusSide::Right, SelectionKind::Text))
            .status
            .expect("fixture has room for status");
        assert!(stacked.stacked);
        assert_eq!(stacked.centered_width_limit, stacked.document_width_limit);
    }

    #[test]
    fn sheet_hides_selection_and_tools_clamp_to_the_available_span() {
        let mut input = input(432.25, StatusSide::Left, SelectionKind::Table);
        input
            .status
            .as_mut()
            .expect("fixture configures status")
            .selection_width = Some(300.);
        assert!(
            lower(input)
                .status
                .expect("fixture has room for status")
                .stacked
        );
        input.sheet_open = true;
        let status = lower(input).status.expect("fixture has room for status");
        assert!(!status.stacked);
        assert_eq!(status.selection, None);
        assert_eq!(status.shell.height, 28.);

        input.status = None;
        input.tools_width = 500.;
        let tools = lower(input).tools.expect("fixture has room for tools");
        assert_eq!(tools.left, 14.);
        assert_eq!(tools.width, 404.25);
        input.tools_width = 0.;
        assert_eq!(lower(input).clearance, 0.);
    }

    #[test]
    fn narrow_sheet_keeps_document_status_beside_wide_tools_on_either_side() {
        for side in [StatusSide::Left, StatusSide::Right] {
            let mut input = input(430., side, SelectionKind::Table);
            input.tools_width = 400.;
            input.sheet_open = true;
            input
                .status
                .as_mut()
                .expect("fixture configures status")
                .selection_width = Some(300.);
            let layout = lower(input);
            let tools = layout.tools.expect("fixture has room for tools");
            let status = layout
                .status
                .expect("sheet keeps the document status visible");
            assert!(!status.stacked);
            assert_eq!(status.selection, None);
            assert_eq!(status.shell.width, 34.);
            assert_eq!(status.document.width, 28.);
            assert_eq!(tools.width, 358.);
            match side {
                StatusSide::Left => {
                    assert_eq!(status.shell.left, 14.);
                    assert_eq!(tools.left - (status.shell.left + status.shell.width), 10.);
                }
                StatusSide::Right => {
                    assert_eq!(tools.left, 14.);
                    assert_eq!(status.shell.left - (tools.left + tools.width), 10.);
                }
            }
        }
    }
}
