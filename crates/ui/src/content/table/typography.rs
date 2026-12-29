use super::{Cell, CellKind, Deref, Font, FontWeight, GridState, TablePane};
use gpui::{
    App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId, LayoutId,
    LineLayout, Pixels, ShapedLine, SharedString, TextRun, Window, prelude::*, px,
};
use pell_views::table_style::{Font as Family, Places, Role, Scale, Style, Text};
use std::sync::{Arc, LazyLock};

static LINING: LazyLock<gpui::FontFeatures> =
    LazyLock::new(|| gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1), ("lnum".into(), 1)])));

pub(super) fn native_font(base: &Font, text: &Text) -> Font {
    let mut font = base.clone();
    font.family = match &text.font {
        Family::Sans => base.family.clone(),
        Family::Serif => {
            font.features = LINING.clone();
            if cfg!(target_os = "macos") {
                ".AppleSystemUIFontSerif".into()
            } else {
                "Georgia".into()
            }
        }
        Family::Mono => crate::content::line::TextRole::Mono.run(0, 0).font.family,
        Family::Rounded if cfg!(target_os = "macos") => ".AppleSystemUIFontRounded".into(),
        Family::Rounded => "Arial Rounded MT Bold".into(),
        Family::Family(name) => name.clone().into(),
    };
    font.weight = FontWeight(f32::from(text.weight.value()));
    font.style = if text.italic {
        gpui::FontStyle::Italic
    } else {
        gpui::FontStyle::Normal
    };
    font
}

// GPUI returns its default sans face for an unknown family. Use the
// direct mapping to distinguish that from an installed system serif.
pub(crate) fn resolved_font(base: &Font, text: &Text, window: &Window) -> Font {
    let mut font = native_font(base, text);
    if text.font == Family::Serif {
        let system = window.text_system();
        let id = system.resolve_font(&font);
        if system
            .get_font_for_id(id)
            .is_none_or(|direct| direct.family != font.family)
        {
            font.family = "Times New Roman".into();
        }
    }
    font
}

// GPUI has no tracking property. Move shaped clusters as units, leaving
// the shared font cache, ligatures and combining marks intact.
pub(super) fn shape(
    text: &str,
    size: Pixels,
    run: TextRun,
    tracking: f32,
    window: &Window,
) -> ShapedLine {
    let mut line = window
        .text_system()
        .shape_line(text.to_owned().into(), size, &[run], None);
    if tracking > 0. {
        let mut runs = line.runs.clone();
        let mut previous = None;
        let mut shift = px(0.);
        for run in &mut runs {
            let mut glyphs = std::mem::take(&mut run.glyphs).into_vec();
            for glyph in &mut glyphs {
                if previous
                    .replace(glyph.index)
                    .is_some_and(|last| last != glyph.index)
                {
                    shift += size * tracking;
                }
                glyph.position.x += shift;
            }
            run.glyphs = gpui::ShapedGlyphs::from_vec(glyphs);
        }
        *line = Arc::new(LineLayout {
            runs,
            width: line.width + shift,
            font_size: size,
            ascent: line.ascent,
            descent: line.descent,
            len: line.len(),
        });
    }
    line
}

// Recheck the shaped result, since even an ellipsis can exceed the remaining
// space. The gap belongs to the text and disappears with it.
fn group_positions(
    align: gpui::TextAlign,
    room: Pixels,
    text: Pixels,
    marker: Option<(Pixels, Pixels)>,
) -> (Option<Pixels>, Pixels) {
    let (gap, turn) = marker.unwrap_or_default();
    let show_text = marker.is_none() || (text > px(0.) && text + gap + turn <= room);
    let advance = if show_text { text + gap } else { px(0.) };
    let extra = (room - advance - turn).max(px(0.));
    let start = match align {
        gpui::TextAlign::Left => px(0.),
        gpui::TextAlign::Center => extra / 2.,
        gpui::TextAlign::Right => extra,
    };
    (show_text.then_some(start), start + advance)
}

// Delegate to the same text element a String creates. Observe its final
// layout during paint without adding a second layout node or shaping again.
struct Label {
    text: SharedString,
    base: crate::surfaces::Layer,
    opacity: f32,
}

pub(super) fn label(
    cell: gpui::Div,
    text: String,
    base: &crate::surfaces::Layer,
    opacity: f32,
) -> gpui::Div {
    if !base.enabled() || text.is_empty() {
        return cell.child(text);
    }
    cell.child(Label {
        text: text.into(),
        base: base.clone(),
        opacity,
    })
}

impl Element for Label {
    type RequestLayoutState = <SharedString as Element>::RequestLayoutState;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.text.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .prepaint(id, inspector, bounds, layout, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
        let mask = window.content_mask().bounds;
        self.base.mark_base(window, mask, |source| {
            let lines = layout.line_layouts();
            let [line] = lines.as_slice() else {
                source.missing(mask);
                return;
            };
            if !line.wrap_boundaries.is_empty() {
                source.missing(mask);
                return;
            }
            let bounds = layout.bounds();
            let mut origin = bounds.origin;
            let width = bounds.size.width;
            let line = &line.unwrapped_layout;
            origin.x = match window.text_style().text_align {
                gpui::TextAlign::Left => origin.x,
                gpui::TextAlign::Center => (origin.x * 2. + width - line.width) / 2.,
                gpui::TextAlign::Right => origin.x + width - line.width,
            };
            record_line(
                source,
                window,
                origin,
                layout.line_height(),
                line,
                self.opacity,
            );
        });
    }
}

fn record_line(
    source: &mut crate::surfaces::Source,
    window: &Window,
    origin: gpui::Point<Pixels>,
    height: Pixels,
    line: &Arc<LineLayout>,
    opacity: f32,
) {
    let style = window.text_style();
    let color = |ink: gpui::Hsla| {
        let rgba = ink.to_rgb();
        pell_design::appearance::Color {
            rgb: u32::from(rgba) >> 8,
            alpha: rgba.a * opacity,
        }
    };
    source.line_color(origin, height, line, color(style.color));
    if let Some(underline) = style.underline {
        if line.width <= px(0.) || underline.wavy {
            source.missing(window.content_mask().bounds);
            return;
        }
        let at = origin
            + gpui::point(
                px(0.),
                gpui::underline_y_offset(height, line.ascent, line.descent),
            );
        let bounds = window
            .underline_bounds(at, line.width, &underline)
            .map(|p| px(p.0 / window.scale_factor()));
        let ink = color(underline.color.unwrap_or(style.color));
        source.rect(bounds, ink.rgb, ink.alpha);
    }
}

pub(super) fn preview(
    text: String,
    tracking: f32,
    turn_gap: Option<f32>,
    base: crate::surfaces::Layer,
    opacity: f32,
) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |area, (), window, cx| {
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let make = |s: &str| shape(s, size, style.to_run(s.len()), tracking, window);
            let marker = turn_gap.map(|gap| (px(gap), make(super::TURN)));
            let metrics = marker.as_ref().map(|(gap, turn)| (*gap, turn.width));
            let room = area.size.width - metrics.map_or(px(0.), |(gap, width)| gap + width);
            let mut line = make(&text);
            if line.width > room && room > px(0.) {
                let available = room - make("…").width - size * tracking;
                let end = line.index_for_x(available).unwrap_or(0);
                line = make(&format!("{}…", &text[..end]));
            }
            let (start, turn_at) =
                group_positions(style.text_align, area.size.width, line.width, metrics);
            let height = style.line_height_in_pixels(window.rem_size());
            // The canvas excludes cell padding and the sort target. Intersect
            // it with the moving band and fade masks even for a lone marker.
            window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
                let mut paint = |line: &ShapedLine, x| {
                    let origin = area.origin + gpui::point(x, px(0.));
                    let painted =
                        line.paint(origin, height, gpui::TextAlign::Left, None, window, cx);
                    base.mark_base(window, area, |source| {
                        if painted.is_ok() {
                            record_line(source, window, origin, height, line, opacity);
                        } else {
                            source.missing(area);
                        }
                    });
                };
                if let Some(x) = start {
                    paint(&line, x);
                }
                if let Some((_, turn)) = marker {
                    paint(&turn, turn_at);
                }
            });
        },
    )
    .size_full()
}

pub(super) fn display(cell: &Cell, text: &Text, scale: Option<Scale>, places: Places) -> String {
    let preview = cell.preview();
    if let Some(scale) = scale.filter(|_| cell.kind == CellKind::Value && !cell.clipped()) {
        text.case
            .display(&scale.display(preview, places))
            .into_owned()
    } else {
        text.case.display(preview).into_owned()
    }
}

// Define storage and traversal together. The exhaustive index matches require
// every new Role to have a field, independent of discriminants or field order.
macro_rules! role_map {
    ($($role:ident => $field:ident),+) => {
        #[derive(Clone, Default, PartialEq, Eq)]
        pub(super) struct RoleMap<T> { $($field: T),+ }

        impl<T> RoleMap<T> {
            pub fn new(mut make: impl FnMut(Role) -> T) -> Self {
                Self { $($field: make(Role::$role)),+ }
            }
            pub fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> RoleMap<U> {
                RoleMap::new(|role| f(&self[role]))
            }
            pub fn entries_mut(&mut self) -> impl Iterator<Item = (Role, &mut T)> {
                [$( (Role::$role, &mut self.$field) ),+].into_iter()
            }
        }
        impl<T> std::ops::Index<Role> for RoleMap<T> {
            type Output = T;
            fn index(&self, role: Role) -> &T {
                match role { $(Role::$role => &self.$field),+ }
            }
        }
        impl<T> std::ops::IndexMut<Role> for RoleMap<T> {
            fn index_mut(&mut self, role: Role) -> &mut T {
                match role { $(Role::$role => &mut self.$field),+ }
            }
        }
    };
}
role_map!(Header => header, Row => row, Number => number, Pinned => pinned, Total => total);

pub(super) struct Metrics {
    pub text: RoleMap<Text>,
    pub places: Places,
    scales: Option<Arc<[Option<Scale>]>>,
    header: bool,
    pins: usize,
    total: Option<usize>,
}

impl Default for Metrics {
    fn default() -> Self {
        Self::from_style(&Style::default())
    }
}

impl Metrics {
    fn from_style(style: &Style) -> Self {
        Self {
            text: RoleMap::new(|role| {
                let mut text = style.resolved_text(role);
                // Paint and alignment do not change advances or shaping.
                text.ink = pell_views::table_style::Ink::Normal;
                text.underline = false;
                text.align = pell_views::table_style::Align::Left;
                text
            }),
            places: style.places,
            scales: None,
            header: false,
            pins: 0,
            total: None,
        }
    }

    pub fn new(grid: &GridState<'_, impl Deref<Target = TablePane>>) -> Self {
        Self {
            scales: grid.numeric_scales(),
            header: grid.header(),
            pins: grid
                .layout_pins()
                .min(grid.index().columns().saturating_sub(1)),
            total: grid.visible_total().then(|| grid.index().records() - 1),
            ..Self::from_style(grid.style())
        }
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.text == other.text
            && self.places == other.places
            && self.header == other.header
            && self.pins == other.pins
            && self.total == other.total
            && match (&self.scales, &other.scales) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    pub fn scale(&self, column: usize) -> Option<Scale> {
        self.scales.as_ref()?.get(column).copied().flatten()
    }

    // Always reserve heading space for record zero. Measure both pinned and
    // ordinary text because a narrower viewport can reduce the effective pins.
    pub fn roles(&self, row: usize, column: usize) -> impl Iterator<Item = Role> {
        let header = row == 0;
        let body = !header || !self.header;
        let total = self.total == Some(row);
        let numeric = self.scale(column).is_some();
        let data = if total {
            Role::Total
        } else if numeric {
            Role::Number
        } else {
            Role::Row
        };
        let reserve_body = !header
            || total
            || numeric
            || self.text[Role::Row] != Metrics::default().text[Role::Row]
            || self.text[Role::Header] != Metrics::default().text[Role::Header];
        [
            header.then_some(Role::Header),
            (body && reserve_body).then_some(data),
            (body && !total && column < self.pins).then_some(Role::Pinned),
        ]
        .into_iter()
        .flatten()
    }
}

#[test]
fn short_multiline_preview_aligns_text_and_turn_as_one_run() {
    use gpui::TextAlign::*;
    for width in [20., 22.] {
        let start = |align| {
            let (text, turn) = group_positions(align, px(100.), px(width), Some((px(7.), px(9.))));
            let x = text.expect("short text fits");
            assert_eq!(turn, x + px(width + 7.));
            x.as_f32()
        };
        assert_eq!(start(Left), 0.);
        assert_eq!(start(Center) + (width + 16.) / 2., 50.);
        assert_eq!(start(Right) + width + 16., 100.);
    }
}

#[test]
fn narrow_multiline_cells_prioritize_the_turn_inside_the_content_box() {
    use gpui::TextAlign::*;
    let gap = px(super::TURN_GAP);
    let body = px(40. - 2. * 10.);
    let heading = px(56. - 10. - super::paint::SORT_SPACE);
    for room in [body, heading] {
        for (align, fraction) in [(Left, 0.), (Center, 0.5), (Right, 1.)] {
            for turn in [px(10.), px(16.), room, px(24.)] {
                let (text, x) = group_positions(align, room, px(18.), Some((gap, turn)));
                assert_eq!(text, None);
                assert_eq!(x, (room - turn).max(px(0.)) * fraction);
            }
        }
    }
}

#[test]
fn serif_requests_lining_tabular_figures() {
    let mut text = Style::default().row;
    text.font = Family::Serif;
    let font = native_font(&gpui::font("system-ui"), &text);
    for tag in ["lnum", "tnum"] {
        assert!(
            font.features
                .0
                .iter()
                .any(|(name, on)| name == tag && *on == 1)
        );
    }
    #[cfg(target_os = "macos")]
    assert_eq!(font.family.as_str(), ".AppleSystemUIFontSerif");
}

#[test]
fn system_faces_keep_grid_weights_and_number_features() {
    use pell_views::table_style::Preset;
    let mut base = gpui::font(".SystemUIFont");
    base.features = super::TABULAR.clone();
    let mut editorial = Preset::Editorial.style();
    for family in [Family::Serif, Family::Rounded] {
        editorial.apply(pell_views::table_style::Change::Font(family.clone()));
        let metrics = Metrics::from_style(&editorial);
        for (role, weight) in [(Role::Header, 600.), (Role::Row, 400.), (Role::Total, 600.)] {
            let font = native_font(&base, &metrics.text[role]);
            assert_eq!(font.weight, FontWeight(weight));
            if family == Family::Rounded {
                assert_eq!(font.features.0, base.features.0);
                #[cfg(target_os = "macos")]
                assert_eq!(font.family.as_str(), ".AppleSystemUIFontRounded");
            } else {
                assert_eq!(font.features.0, LINING.0);
                #[cfg(target_os = "macos")]
                assert_eq!(font.family.as_str(), ".AppleSystemUIFontSerif");
            }
        }
    }
}

#[test]
fn each_role_keeps_its_face_from_projection_to_shaping_and_paint() {
    use pell_views::table_style::{Layout, Theme};
    let mut style = Style::default();
    let cases = [
        (Role::Header, Family::Serif),
        (Role::Row, Family::Mono),
        (Role::Number, Family::Rounded),
        (Role::Pinned, Family::Sans),
        (Role::Total, Family::Family("Test".into())),
    ];
    for (role, font) in &cases {
        pell_views::presentation::styles::font(&mut style, Some(*role), font.clone());
    }
    let mut metrics = Metrics::from_style(&style);
    let grid = style.resolve(
        Layout {
            columns: 3,
            rows: 4,
            header: true,
            pins: 1,
            total: true,
        },
        Theme::default(),
    );
    let faces = metrics.text.map(|text| text.font.clone());
    for (role, font) in cases {
        assert_eq!(faces[role], font);
        assert_eq!(grid.text(role).font, font);
        assert_eq!(
            pell_views::presentation::styles::resolved(&style, role).font,
            font
        );
    }
    for (role, text) in metrics.text.entries_mut() {
        assert_eq!(text.font, faces[role]);
    }
}
