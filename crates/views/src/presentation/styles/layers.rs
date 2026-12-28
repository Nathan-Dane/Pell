use super::labels as l;
use crate::table_style::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Styles,
    Table,
    Header,
    Rows,
    Lines,
    Pinned,
    Total,
}
impl Part {
    pub const ALL: [(Self, &'static str); 7] = [
        (Self::Styles, l::STYLES),
        (Self::Table, l::TABLE),
        (Self::Header, l::HEADER),
        (Self::Rows, l::ROWS),
        (Self::Lines, l::LINES),
        (Self::Pinned, l::PINNED),
        (Self::Total, l::TOTAL),
    ];
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Size(Role),
    Places,
}

/// Rows has two text editors. Moving to shared controls keeps the most
/// recently focused editor as the target of formatting shortcuts.
#[derive(Default)]
pub struct TextFocus {
    numbers: bool,
}

impl TextFocus {
    pub fn visit(&mut self, role: Option<Role>) {
        match role {
            Some(Role::Number) => self.numbers = true,
            Some(Role::Row) => self.numbers = false,
            _ => {}
        }
    }

    pub fn target(&self, part: Part) -> Option<Role> {
        match part {
            Part::Rows if self.numbers => Some(Role::Number),
            Part::Rows => Some(Role::Row),
            Part::Pinned => Some(Role::Pinned),
            Part::Total => Some(Role::Total),
            Part::Header => Some(Role::Header),
            _ => None,
        }
    }
}

pub struct OptionView {
    pub enabled: bool,
    pub label: String,
    pub selected: bool,
    pub style: Style,
}
pub struct Group {
    pub label: &'static str,
    pub options: Vec<OptionView>,
    pub step: Option<Step>,
    pub role: Option<Role>,
}
impl Group {
    pub fn follows_parent(&self) -> bool {
        self.options
            .last()
            .is_some_and(|o| o.label == l::LINK && o.selected)
    }

    /// An empty set of formatting toggles is a valid independent choice.
    /// Only picture sets can be inactive because another set hides them.
    pub fn inactive(&self) -> bool {
        self.role.is_none() && !self.options.iter().any(|o| o.selected)
    }
}
type Labels = (&'static str, &'static [&'static str]);
fn choices<T: Clone + PartialEq>(
    s: &Style,
    labels: Labels,
    values: &[T],
    current: Option<&T>,
    set: impl Fn(&mut Style, T),
) -> Group {
    let options = values
        .iter()
        .zip(labels.1)
        .map(|(value, label)| {
            let mut style = s.clone();
            set(&mut style, value.clone());
            OptionView {
                enabled: true,
                label: (*label).into(),
                selected: Some(value) == current,
                style,
            }
        })
        .collect();
    Group {
        label: labels.0,
        options,
        step: None,
        role: None,
    }
}
const FONTS: [Font; 4] = [Font::Sans, Font::Serif, Font::Mono, Font::Rounded];

/// Shade dots use the preview ground, independent of the selected button.
/// The header swatches also supply the matching Pinned and Total fills.
pub fn shade_sample(theme: Theme, header: Header, label: &str, index: usize) -> Option<u32> {
    let over = |alpha| theme.slate(alpha).over(0x232a35);
    let head = if !theme.dark {
        [0xe6ebf3, 0xcbd4e4, 0x41536d]
    } else if theme.contrast {
        [over(0.22), over(0.34), 0x586889]
    } else {
        [0x343c48, 0x424b5a, 0x586889]
    };
    if label == l::HEAD_FILL.0 {
        return head.get(index.checked_sub(1)?).copied();
    }
    if label == l::ACCENT.0 {
        return match index {
            1 => Some(if theme.dark {
                over(if theme.contrast { 0.12 } else { 0.07 })
            } else {
                0xf1f3f8
            }),
            2 => Some(match header {
                Header::Deep => head[1],
                Header::Solid => head[2],
                Header::None | Header::Tint => head[0],
            }),
            _ => None,
        };
    }
    let shades = if label == l::LINE_SHADE.0 {
        if theme.dark {
            [over(0.26), over(0.58)]
        } else {
            [0xcbd4e4, 0x8da1bf]
        }
    } else if label == l::FILL_SHADE.0 {
        if theme.dark {
            [over(0.05), over(0.10)]
        } else {
            [0xf1f3f8, 0xe6ebf3]
        }
    } else {
        return None;
    };
    shades.get(index).copied()
}

/// Hidden dependencies remain selectable. Style::apply restores their prerequisites.
pub fn groups(s: &Style, part: Part) -> Vec<Group> {
    let v = s.visible();
    let mut list = Vec::new();
    match part {
        Part::Styles => {}
        Part::Table => {
            list.push(choices(s, l::FONTS, &FONTS, s.common_font(), |s, f| {
                s.apply(Change::Font(f))
            }));
            list.push(choices(
                s,
                l::SURFACE,
                Surface::ALL,
                Some(&s.surface),
                |s, x| s.surface = x,
            ));
            list.push(choices(
                s,
                l::PIECES,
                Pieces::ALL,
                Some(&s.pieces),
                |s, x| s.apply(Change::Pieces(x)),
            ));
            list.push(choices(
                s,
                l::CORNERS,
                Corners::ALL,
                v.corners.as_ref(),
                |s, x| s.apply(Change::Corners(x)),
            ));
        }
        Part::Header => {
            list.push(choices(
                s,
                l::HEAD_FILL,
                Header::ALL,
                Some(&s.header),
                |s, x| s.header = x,
            ));
            text(&mut list, s, Role::Header);
            list.push(choices(
                s,
                l::HEAD_LINE,
                HeaderLine::ALL,
                Some(&v.header_line),
                |s, x| s.apply(Change::HeaderLine(x)),
            ));
        }
        Part::Rows => {
            list.push(choices(s, l::FILL, Fill::ALL, Some(&s.fill), |s, x| {
                s.apply(Change::Fill(x))
            }));
            list.push(choices(
                s,
                l::FILL_SHADE,
                Shade::ALL,
                v.fill_shade.as_ref(),
                |s, x| s.apply(Change::FillShade(x)),
            ));
            text(&mut list, s, Role::Row);
            text(&mut list, s, Role::Number);
            let mut marks = choices(s, l::MARKS, Numbers::ALL, Some(&s.numbers), |s, x| {
                s.numbers = x
            });
            marks.role = Some(Role::Number);
            list.push(marks);
            let mut decimals = choices(s, l::PLACES, Places::ALL, Some(&s.places), |s, x| {
                s.places = x
            });
            decimals.role = Some(Role::Number);
            decimals.step = Some(Step::Places);
            list.push(decimals);
        }
        Part::Lines => {
            list.push(choices(
                s,
                l::ROWS_LINE,
                RowLines::ALL,
                Some(&v.rows),
                |s, x| s.apply(Change::Rows(x)),
            ));
            list.push(choices(
                s,
                l::COLS_LINE,
                ColumnLines::ALL,
                Some(&v.columns),
                |s, x| s.apply(Change::Columns(x)),
            ));
            list.push(choices(
                s,
                l::PATTERN,
                Pattern::ALL,
                v.pattern.as_ref(),
                |s, x| s.apply(Change::Pattern(x)),
            ));
            list.push(choices(
                s,
                l::LINE_SHADE,
                Shade::ALL,
                v.line_shade.as_ref(),
                |s, x| s.apply(Change::LineShade(x)),
            ));
            list.push(choices(s, l::EDGE, Edge::ALL, Some(&v.edge), |s, x| {
                s.apply(Change::Edge(x))
            }));
            list.push(choices(
                s,
                l::STROKE,
                Stroke::ALL,
                v.stroke.as_ref(),
                |s, x| s.apply(Change::Stroke(x)),
            ));
        }
        Part::Pinned => {
            list.push(choices(
                s,
                l::ACCENT,
                Accent::ALL,
                Some(&s.pinned_fill),
                |s, x| s.pinned_fill = x,
            ));
            text(&mut list, s, Role::Pinned);
        }
        Part::Total => {
            list.push(choices(
                s,
                l::ACCENT,
                Accent::ALL,
                Some(&s.total_fill),
                |s, x| s.total_fill = x,
            ));
            text(&mut list, s, Role::Total);
            list.push(choices(
                s,
                l::TOTAL_LINE,
                TotalLine::ALL,
                Some(&v.total_line),
                |s, x| s.apply(Change::TotalLine(x)),
            ));
        }
    }
    list
}

fn linked(s: &mut Style, role: Role) -> Option<&mut Overrides> {
    match role {
        Role::Pinned => Some(&mut s.pinned),
        Role::Total => Some(&mut s.total),
        Role::Number => Some(&mut s.number),
        _ => None,
    }
}
fn direct(s: &mut Style, role: Role) -> &mut Text {
    match role {
        Role::Header => &mut s.head,
        Role::Row => &mut s.row,
        _ => unreachable!(),
    }
}

/// Step from the last published value so repeats never submit a stale style.
pub fn size_step(s: &Style, role: Role, delta: i8) -> Option<Style> {
    let current = resolved(s, role).size;
    let size = current.saturating_add_signed(delta).clamp(10, 18);
    let mut next = s.clone();
    if delta == 0 {
        linked(&mut next, role)?.size = None;
    } else if size == current {
        return None;
    } else if let Some(overrides) = linked(&mut next, role) {
        overrides.size = Some(size);
    } else {
        direct(&mut next, role).size = size;
    }
    (next != *s).then_some(next)
}

pub fn toggle(s: &mut Style, role: Role, switch: Toggle) {
    match role {
        Role::Number => s.number.toggle(&s.row, switch),
        Role::Pinned => s.pinned.toggle(&s.head, switch),
        Role::Total => s.total.toggle(&s.head, switch),
        _ => direct(s, role).toggle(switch),
    }
}
/// The search field and the list share the same bounded set of valid choices.
pub struct FontEntry {
    pub name: String,
    pub family: Option<Font>,
    pub style: Style,
    pub selected: bool,
}
pub fn font_entries(
    s: &Style,
    part: Part,
    role: Option<Role>,
    installed: &[String],
    query: &str,
) -> Vec<FontEntry> {
    let query = query.trim().to_lowercase();
    let matches = |name: &str| name.to_lowercase().contains(&query);
    let mut list = Vec::new();
    if let Some(g) = groups(s, part)
        .into_iter()
        .find(|g| g.label == l::FONT && g.role == role)
    {
        let inherited = g.follows_parent();
        for o in g.options.into_iter().filter(|o| matches(&o.label)) {
            let link = o.label == l::LINK;
            let family = if link {
                None
            } else {
                role.map(|r| resolved(&o.style, r).font)
                    .or_else(|| o.style.common_font().cloned())
            };
            list.push(FontEntry {
                name: o.label,
                family,
                style: o.style,
                selected: o.selected && (link || !inherited),
            });
        }
    }
    // Keep a selected installed face reachable even outside the first page.
    let active = role
        .map(|r| resolved(s, r).font)
        .or_else(|| s.common_font().cloned());
    let mut names: Vec<_> = installed
        .iter()
        .filter(|n| !n.starts_with('.') && matches(n))
        .take(80)
        .collect();
    if let Some(Font::Family(current)) = active
        && !current.starts_with('.')
        && matches(&current)
        && !names.contains(&&current)
        && let Some(name) = installed.iter().find(|n| **n == current)
    {
        names.pop();
        names.push(name);
    }
    for name in names {
        let mut style = s.clone();
        let family = Font::Family(name.clone());
        font(&mut style, role, family.clone());
        let selected = if role.is_none() {
            s.common_font() == Some(&family)
        } else {
            style == *s
        };
        list.push(FontEntry {
            name: name.clone(),
            family: Some(family),
            style,
            selected,
        });
    }
    list
}
pub fn submitted_font(entries: &[FontEntry], query: &str) -> Option<Style> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    entries
        .iter()
        .find(|e| e.name.to_lowercase() == query)
        .or_else(|| (entries.len() == 1).then(|| &entries[0]))
        .map(|e| e.style.clone())
}

pub fn font(s: &mut Style, role: Option<Role>, font: Font) {
    match role {
        None => s.apply(Change::Font(font)),
        Some(r) => {
            if let Some(o) = linked(s, r) {
                o.font = Some(font)
            } else {
                direct(s, r).font = font
            }
        }
    }
}
fn text(list: &mut Vec<Group>, s: &Style, role: Role) {
    let (t, own) = match role {
        Role::Header => (s.head.clone(), None),
        Role::Row => (s.row.clone(), None),
        Role::Number => (s.number.resolve(&s.row), Some(&s.number)),
        Role::Pinned => (s.pinned.resolve(&s.head), Some(&s.pinned)),
        Role::Total => (s.total.resolve(&s.head), Some(&s.total)),
    };
    let start = list.len();
    if let Some(o) = own {
        let mut style = s.clone();
        *linked(&mut style, role).expect("linked role") = Overrides::default();
        list.push(Group {
            label: if role == Role::Number {
                l::NUMBERS
            } else {
                l::TEXT
            },
            options: vec![OptionView {
                enabled: true,
                label: if role == Role::Number {
                    l::LINK_ROW
                } else {
                    l::LINK_HEAD
                }
                .into(),
                selected: o == &Overrides::default(),
                style,
            }],
            step: None,
            role: Some(role),
        });
    }
    // A linked field follows later parent changes independently of the others.
    macro_rules! field {
        ($name:ident,$labels:expr,$values:expr) => {{
            let mut group = choices(s, $labels, $values, Some(&t.$name), |s, x| {
                if let Some(o) = linked(s, role) {
                    o.$name = Some(x)
                } else {
                    direct(s, role).$name = x
                }
            });
            if let Some(o) = own {
                let mut style = s.clone();
                linked(&mut style, role).expect("linked role").$name = None;
                group.options.push(OptionView {
                    enabled: true,
                    label: l::LINK.into(),
                    selected: o.$name.is_none(),
                    style,
                });
            }
            list.push(group);
        }};
    }
    field!(font, l::FONTS, &FONTS);
    field!(weight, l::WEIGHT, Weight::ALL);
    let mut switches = Vec::new();
    for (switch, label, selected) in [
        (Toggle::Bold, l::BOLD, t.weight.value() >= 600),
        (Toggle::Italic, l::ITALIC, t.italic),
        (Toggle::Underline, l::UNDERLINE, t.underline),
    ] {
        let mut style = s.clone();
        toggle(&mut style, role, switch);
        switches.push(OptionView {
            enabled: true,
            label: label.into(),
            selected,
            style,
        });
    }
    if let Some(o) = own {
        let mut style = s.clone();
        linked(&mut style, role).expect("linked role").link_style();
        switches.push(OptionView {
            enabled: true,
            label: l::LINK.into(),
            selected: o.weight.is_none() && o.italic.is_none() && o.underline.is_none(),
            style,
        });
    }
    list.push(Group {
        label: l::STYLE,
        options: switches,
        step: None,
        role: Some(role),
    });
    let sizes = [
        t.size.saturating_sub(1).max(10),
        t.size,
        (t.size + 1).min(18),
    ];
    field!(size, (l::SIZE, &[l::LESS, "", l::MORE]), &sizes);
    let size = list.last_mut().expect("size choices");
    // A clamped step must not turn a linked value into a local override.
    for index in [0, 2] {
        let option = &mut size.options[index];
        let next = size_step(s, role, if index == 0 { -1 } else { 1 });
        option.enabled = next.is_some();
        option.selected = false;
        option.style = next.unwrap_or_else(|| s.clone());
    }
    // The displayed value restores the parent size. Writing the displayed
    // number back as an override would silently break an existing link.
    let center = &mut size.options[1];
    center.label = t.size.to_string();
    center.style = size_step(s, role, 0).unwrap_or_else(|| s.clone());
    size.step = Some(Step::Size(role));
    field!(case, l::CASE, Case::ALL);
    field!(ink, l::INK, Ink::ALL);
    // Row text and numbers supply the alignment that "Column" follows.
    let alignments = match role {
        Role::Row | Role::Number => &[Align::Left, Align::Center, Align::Right][..],
        _ => Align::ALL,
    };
    field!(align, l::ALIGN, alignments);
    for group in &mut list[start..] {
        group.role = Some(role);
    }
}

pub fn resolved(s: &Style, role: Role) -> Text {
    match role {
        Role::Header => s.head.clone(),
        Role::Row => s.row.clone(),
        Role::Number => s.number.resolve(&s.row),
        Role::Pinned => s.pinned.resolve(&s.head),
        Role::Total => s.total.resolve(&s.head),
    }
}

/// Reset exactly one set, preserving unrelated overrides, including hidden ones.
pub fn reset_set(s: &Style, base: &Style, part: Part, label: &str) -> Option<Style> {
    let mut next = s.clone();
    macro_rules! copy { ($($field:ident),+) => {{$(next.$field=base.$field.clone();)+}} }
    match part {
        Part::Styles => return None,
        Part::Table if label == l::FONT => {
            s.common_font()?;
            next.head.font = base.head.font.clone();
            next.row.font = base.row.font.clone();
            next.number.font = base.number.font.clone();
            next.total.font = base.total.font.clone();
            next.pinned.font = base.pinned.font.clone();
        }
        Part::Table if label == l::SURFACE.0 => copy!(surface),
        Part::Table if label == l::PIECES.0 => copy!(pieces),
        Part::Table if label == l::CORNERS.0 => copy!(corners),
        Part::Header if label == l::HEAD_FILL.0 => copy!(header),
        Part::Header if label == l::HEAD_LINE.0 => copy!(header_line),
        Part::Header if label == l::TEXT => copy!(head),
        Part::Rows if label == l::FILL.0 => copy!(fill),
        Part::Rows if label == l::FILL_SHADE.0 => copy!(fill_shade),
        Part::Rows if label == l::TEXT => copy!(row),
        Part::Rows if label == l::NUMBERS => copy!(number, numbers, places),
        Part::Lines if label == l::ROWS_LINE.0 => copy!(rows),
        Part::Lines if label == l::COLS_LINE.0 => copy!(columns),
        Part::Lines if label == l::PATTERN.0 => copy!(pattern),
        Part::Lines if label == l::LINE_SHADE.0 => copy!(line_shade),
        Part::Lines if label == l::EDGE.0 || label == l::STROKE.0 => copy!(edge, stroke),
        Part::Pinned if label == l::ACCENT.0 => copy!(pinned_fill),
        Part::Pinned if label == l::TEXT => copy!(pinned),
        Part::Total if label == l::ACCENT.0 => copy!(total_fill),
        Part::Total if label == l::TOTAL_LINE.0 => copy!(total_line),
        Part::Total if label == l::TEXT => copy!(total),
        _ => return None,
    }
    (next != *s).then_some(next)
}

pub fn changed(s: &Style, b: &Style, part: Part) -> bool {
    match part {
        Part::Styles => false,
        Part::Table => {
            s.surface != b.surface
                || s.pieces != b.pieces
                || s.corners != b.corners
                || reset_set(s, b, part, l::FONT).is_some()
        }
        Part::Header => s.header != b.header || s.header_line != b.header_line || s.head != b.head,
        Part::Rows => {
            s.fill != b.fill
                || s.fill_shade != b.fill_shade
                || s.row != b.row
                || s.number != b.number
                || s.places != b.places
                || s.numbers != b.numbers
        }
        Part::Lines => {
            s.rows != b.rows
                || s.columns != b.columns
                || s.pattern != b.pattern
                || s.line_shade != b.line_shade
                || s.edge != b.edge
                || s.stroke != b.stroke
        }
        Part::Pinned => s.pinned_fill != b.pinned_fill || s.pinned != b.pinned,
        Part::Total => {
            s.total_fill != b.total_fill || s.total_line != b.total_line || s.total != b.total
        }
    }
}

pub fn decimal_step(s: &Style, detected: u8, direction: i8) -> Option<Style> {
    let n = match s.places {
        Places::Auto => detected.min(4),
        p => p as u8 - 1,
    };
    let mut next = s.clone();
    next.places = match direction {
        0 => Places::Auto,
        i8::MIN => Places::Zero,
        i8::MAX => Places::ALL[5],
        -1 if n > 0 => Places::ALL[n as usize],
        1 if n < 4 => Places::ALL[n as usize + 2],
        _ => return None,
    };
    (next != *s).then_some(next)
}
