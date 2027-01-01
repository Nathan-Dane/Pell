//! Layout and scrolling in logical pixels. Adapters supply measured line
//! heights and wrapping. Both renderers use these same boxes.
use pell_design::appearance::{
    ICON_SIZES, MENU_GROUP_GAP, MENU_INSET, MENU_ROW_HEIGHT, MENU_ROW_PADDING, SPACING,
};
pub use pell_design::placement::browser::{Area, popup};
const LEAD: f32 = ICON_SIZES[0];

pub const CAPTION_SIZE: f32 = 12.;
pub const CAPTION_LINE: f32 = CAPTION_SIZE * 1.42;
/// Left of a caption, and right of it.
pub const CAPTION_INDENT: f32 = 9.;
const RULE_INDENT: f32 = 6.;
/// The part of a row's width that a rule crosses.
const RULE_WIDTH: f32 = 0.94;
/// Above and below a place's name, once it needs more than a row's height.
const NAME_SPACE: f32 = 4.;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Part<A> {
    Caption,
    Rule,
    Item(A),
}

impl<A> Part<A> {
    /// The least space above and below. Neighbors share the larger of the two
    /// that meet, and the card's padding stays outside them.
    pub fn space(&self) -> (f32, f32) {
        match self {
            Self::Caption => (4., 5.),
            Self::Rule => {
                let gap = (MENU_GROUP_GAP - 1.) / 2.;
                (gap, gap)
            }
            Self::Item(_) => (0., 0.),
        }
    }
}

/// The room for a name beside its icon.
pub fn name_width(menu: f32) -> f32 {
    (menu - 2. * MENU_INSET - 3. * MENU_ROW_PADDING - LEAD).max(0.)
}

/// The height of a place's row, which grows with the lines of its name.
pub fn place_height(lines: usize, painted: f32, row: f32) -> f32 {
    row.max(lines as f32 * painted + 2. * NAME_SPACE)
}

pub fn caption_width(menu: f32) -> f32 {
    (menu - 2. * (MENU_INSET + CAPTION_INDENT)).max(0.)
}

/// The part of the menu that an item is, and how far down the menu to be for it.
/// The first and last items take the menu to its ends, with the space there.
/// Another only has to be in view.
pub fn resting<A>(parts: &[Part<A>], item: usize, limit: f32) -> Option<(usize, Option<f32>)> {
    let items = parts.iter().enumerate();
    let mut items = items.filter(|(_, part)| matches!(part, Part::Item(_)));
    let (part, _) = items.nth(item)?;
    Some(if items.next().is_none() {
        (part, Some(limit))
    } else if item == 0 {
        (0, Some(0.))
    } else {
        (part, None)
    })
}

/// The height of a caption with this many lines. Further lines have the height
/// they are painted with, which is a whole number of device pixels.
pub fn caption_height(lines: usize, painted: f32) -> f32 {
    CAPTION_LINE + lines.saturating_sub(1) as f32 * painted
}

/// The whole lines in this height. Rounding can leave it just short of one.
pub fn whole_lines(height: f32, painted: f32) -> f32 {
    (height / painted + 0.01).floor()
}

/// Shorten a caption that would push the menu past this height to the whole
/// lines that fit. It scrolls on its own, so the items below stay in view.
pub fn fit_caption<A>(
    parts: &[Part<A>],
    rows: &[f32],
    caption: f32,
    painted: f32,
    max_height: f32,
) -> f32 {
    let room = max_height - height(parts, rows, 0.);
    if caption <= room.max(CAPTION_LINE) {
        return caption;
    }
    // Unlike a rounded scroll offset, the available height is a hard limit.
    (room / painted).floor().max(1.) * painted
}

/// How far down a page key moves a caption that shows this much of itself and
/// can move by `limit`. It stops at whole lines, also after the pointer stopped
/// between two, and pages share a line. Other keys, and a caption that fits, are
/// left alone.
pub fn page_caption(key: &str, top: f32, shown: f32, limit: f32, painted: f32) -> Option<f32> {
    if painted <= 0. || limit < painted / 2. {
        return None;
    }
    // GPUI can round the text up by a device pixel, and it rounds the limit, so
    // the pointer can go a little past the last line. Pages count from that line.
    let end = ((limit / painted).round() * painted).min(limit);
    let top = top.min(end);
    let page = (whole_lines(shown, painted) - 1.).max(1.);
    let line = match key {
        "pagedown" => whole_lines(top, painted) + page,
        // The first line shown whole becomes the last.
        "pageup" => (top / painted - 0.01).ceil() - page,
        _ => return None,
    };
    Some((line * painted).clamp(0., end))
}

/// Each part of a menu this wide, from the menu's own corner. Its items have
/// these heights, in order.
pub fn layout<A>(parts: &[Part<A>], rows: &[f32], caption: f32, width: f32) -> Vec<Area> {
    let mut rows = rows.iter().copied();
    let inner = (width - 2. * MENU_INSET).max(0.);
    let mut bottom = MENU_INSET;
    let mut below = 0_f32;
    parts
        .iter()
        .map(|part| {
            let (above, after) = part.space();
            let (indent, width, height) = match part {
                Part::Caption => (CAPTION_INDENT, caption_width(width), caption),
                Part::Rule => (RULE_INDENT, inner * RULE_WIDTH, 1.),
                Part::Item(_) => (0., inner, rows.next().unwrap_or(MENU_ROW_HEIGHT)),
            };
            let area = Area {
                left: MENU_INSET + indent,
                top: bottom + below.max(above),
                width,
                height,
            };
            bottom = area.top + height;
            below = after;
            area
        })
        .collect()
}

/// A menu's full height. Every menu ends with an item, and its width does not
/// change the height.
pub fn height<A>(parts: &[Part<A>], rows: &[f32], caption: f32) -> f32 {
    let last = layout(parts, rows, caption, 0.).pop();
    last.map_or(0., |area| area.top + area.height) + MENU_INSET
}

/// The space above each of these areas, once they are stacked.
pub fn gaps(areas: &[Area]) -> Vec<f32> {
    let mut bottom = MENU_INSET;
    let gap = |area: &Area| area.top - std::mem::replace(&mut bottom, area.top + area.height);
    areas.iter().map(gap).collect()
}

pub fn step(at: usize, count: usize, key: &str, shift: bool) -> Option<usize> {
    if at >= count {
        return None;
    }
    Some(match key {
        "home" => 0,
        "end" => count - 1,
        "up" => (at + count - 1) % count,
        "tab" if shift => (at + count - 1) % count,
        "down" | "tab" => (at + 1) % count,
        _ => return None,
    })
}

/// Keep cancellation physically left of execution, including in RTL.
pub fn decision(width: f32, row: f32) -> [Area; 2] {
    let gap = SPACING[4];
    let button = ((width - 2. * MENU_INSET - gap) / 2.).max(MENU_ROW_HEIGHT);
    [0., 1.].map(|i| Area {
        left: MENU_INSET + (button + gap) * i,
        top: MENU_INSET,
        width: button,
        height: row.max(MENU_ROW_HEIGHT),
    })
}
