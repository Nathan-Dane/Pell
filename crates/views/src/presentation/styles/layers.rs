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

/// Stable identity shared by reset, focus, artwork and keyboard commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GroupId {
    Surface,
    Pieces,
    Corners,
    HeadFill,
    HeadLine,
    Fill,
    FillShade,
    Marks,
    Places,
    RowsLine,
    ColsLine,
    Pattern,
    LineShade,
    Edge,
    Stroke,
    Accent,
    TotalLine,
    Weight,
    Case,
    Ink,
    Align,
    Font,
    Size,
    Style,
    Space,
    Text,
    Numbers,
    DefaultFor,
    Preview,
    Link,
}
impl GroupId {
    pub fn label(self) -> &'static str {
        match self {
            GroupId::Surface => l::SURFACE.0,
            GroupId::Pieces => l::PIECES.0,
            GroupId::Corners => l::CORNERS.0,
            GroupId::HeadFill => l::HEAD_FILL.0,
            GroupId::HeadLine => l::HEAD_LINE.0,
            GroupId::Fill => l::FILL.0,
            GroupId::FillShade => l::FILL_SHADE.0,
            GroupId::Marks => l::MARKS.0,
            GroupId::Places => l::PLACES.0,
            GroupId::RowsLine => l::ROWS_LINE.0,
            GroupId::ColsLine => l::COLS_LINE.0,
            GroupId::Pattern => l::PATTERN.0,
            GroupId::LineShade => l::LINE_SHADE.0,
            GroupId::Edge => l::EDGE.0,
            GroupId::Stroke => l::STROKE.0,
            GroupId::Accent => l::ACCENT.0,
            GroupId::TotalLine => l::TOTAL_LINE.0,
            GroupId::Weight => l::WEIGHT.0,
            GroupId::Case => l::CASE.0,
            GroupId::Ink => l::INK.0,
            GroupId::Align => l::ALIGN.0,
            GroupId::Font => l::FONT,
            GroupId::Size => l::SIZE,
            GroupId::Style => l::STYLE,
            GroupId::Space => l::SPACE,
            GroupId::Text => l::TEXT,
            GroupId::Numbers => l::NUMBERS,
            GroupId::DefaultFor => l::DEFAULT_FOR,
            GroupId::Preview => l::PREVIEW,
            GroupId::Link => l::LINK,
        }
    }
}

/// Fixed sets use the append-only v1 choice order. Inheritance has its
/// own identity even when a role omits some choices.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OptionId {
    RowsLine(RowLines),
    Value(usize),
    Link,
}

pub struct OptionView {
    pub id: OptionId,
    pub enabled: bool,
    pub label: String,
    pub selected: bool,
    pub style: Style,
}
pub struct Group {
    pub id: GroupId,
    pub label: &'static str,
    pub options: Vec<OptionView>,
    pub step: Option<Step>,
    pub role: Option<Role>,
}
impl Group {
    pub fn follows_parent(&self) -> bool {
        self.options
            .iter()
            .any(|o| o.id == OptionId::Link && o.selected)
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
    id: GroupId,
    labels: Labels,
    values: &[T],
    current: Option<&T>,
    set: impl Fn(&mut Style, T),
) -> Group {
    let options = values
        .iter()
        .zip(labels.1)
        .enumerate()
        .map(|(index, (value, label))| {
            let mut style = s.clone();
            set(&mut style, value.clone());
            OptionView {
                id: OptionId::Value(index),
                enabled: true,
                label: (*label).into(),
                selected: Some(value) == current,
                style,
            }
        })
        .collect();
    Group {
        id,
        label: labels.0,
        options,
        step: None,
        role: None,
    }
}
const FONTS: [Font; 4] = [Font::Sans, Font::Serif, Font::Mono, Font::Rounded];

/// Shade dots use the preview ground, independent of the selected button.
/// The header swatches also supply the matching Pinned and Total fills.
pub fn shade_sample(theme: Theme, header: Header, id: GroupId, index: usize) -> Option<u32> {
    let over = |alpha| theme.slate(alpha).over(0x232a35);
    let head = if !theme.dark {
        [0xe6ebf3, 0xcbd4e4, 0x41536d]
    } else if theme.contrast {
        [over(0.22), over(0.34), 0x586889]
    } else {
        [0x343c48, 0x424b5a, 0x586889]
    };
    if id == GroupId::HeadFill {
        return head.get(index.checked_sub(1)?).copied();
    }
    if id == GroupId::Accent {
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
    let shades = if id == GroupId::LineShade {
        if theme.dark {
            [over(0.26), over(0.58)]
        } else {
            [0xcbd4e4, 0x8da1bf]
        }
    } else if id == GroupId::FillShade {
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

fn row_lines(s: &Style, current: RowLines, values: &[RowLines]) -> Group {
    let options = values
        .iter()
        .map(|&rows| {
            let label = match rows {
                RowLines::None => l::ROWS_LINE.1[0],
                RowLines::All => l::ROWS_LINE.1[1],
                RowLines::Fifth => l::ROWS_LINE.1[2],
            };
            let mut style = s.clone();
            style.apply(Change::Rows(rows));
            OptionView {
                id: OptionId::RowsLine(rows),
                enabled: true,
                label: label.into(),
                selected: rows == current,
                style,
            }
        })
        .collect();
    Group {
        id: GroupId::RowsLine,
        label: l::ROWS_LINE.0,
        options,
        step: None,
        role: None,
    }
}

pub enum Block {
    Choice(Group),
    Family(Group),
    Spacing,
    Text(Box<TextBlock>),
}
pub struct TextBlock {
    pub role: Role,
    pub link: Option<Group>,
    pub font: Group,
    pub weight: Group,
    pub switches: Group,
    pub size: Group,
    pub case: Group,
    pub ink: Group,
    pub align: Group,
    pub numbers: Option<NumberControls>,
}
pub struct NumberControls {
    pub marks: Group,
    pub places: Group,
}
impl TextBlock {
    pub fn reset_target(&self) -> GroupId {
        if self.numbers.is_some() {
            GroupId::Numbers
        } else {
            GroupId::Text
        }
    }
}

/// Flat command list for popups and keyboard handling, in panel order.
pub fn groups(s: &Style, part: Part) -> Vec<Group> {
    let mut list = Vec::new();
    for block in blocks(s, part) {
        match block {
            Block::Choice(g) | Block::Family(g) => list.push(g),
            Block::Spacing => {}
            Block::Text(t) => {
                list.extend(t.link);
                list.extend([t.font, t.weight, t.switches, t.size, t.case, t.ink, t.align]);
                if let Some(n) = t.numbers {
                    list.extend([n.marks, n.places]);
                }
            }
        }
    }
    list
}

/// Hidden dependencies remain selectable. Style::apply restores their prerequisites.
pub fn blocks(s: &Style, part: Part) -> Vec<Block> {
    let v = s.visible();
    let mut list = Vec::new();
    match part {
        Part::Styles => {}
        Part::Table => {
            list.push(Block::Family(choices(
                s,
                GroupId::Font,
                l::FONTS,
                &FONTS,
                s.common_font(),
                |s, f| s.apply(Change::Font(f)),
            )));
            list.push(Block::Spacing);
            list.push(Block::Choice(choices(
                s,
                GroupId::Surface,
                l::SURFACE,
                Surface::ALL,
                Some(&s.surface),
                |s, x| s.surface = x,
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::Pieces,
                l::PIECES,
                Pieces::ALL,
                Some(&s.pieces),
                |s, x| s.apply(Change::Pieces(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::Corners,
                l::CORNERS,
                Corners::ALL,
                v.corners.as_ref(),
                |s, x| s.apply(Change::Corners(x)),
            )));
        }
        Part::Header => {
            list.push(Block::Choice(choices(
                s,
                GroupId::HeadFill,
                l::HEAD_FILL,
                Header::ALL,
                Some(&s.header),
                |s, x| s.header = x,
            )));
            list.push(Block::Text(Box::new(text(s, Role::Header))));
            list.push(Block::Choice(choices(
                s,
                GroupId::HeadLine,
                l::HEAD_LINE,
                HeaderLine::ALL,
                Some(&v.header_line),
                |s, x| s.apply(Change::HeaderLine(x)),
            )));
        }
        Part::Rows => {
            list.push(Block::Choice(choices(
                s,
                GroupId::Fill,
                l::FILL,
                Fill::ALL,
                Some(&s.fill),
                |s, x| s.apply(Change::Fill(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::FillShade,
                l::FILL_SHADE,
                Shade::ALL,
                v.fill_shade.as_ref(),
                |s, x| s.apply(Change::FillShade(x)),
            )));
            list.push(Block::Text(Box::new(text(s, Role::Row))));
            list.push(Block::Text(Box::new(text(s, Role::Number))));
        }
        Part::Lines => {
            list.push(Block::Choice(row_lines(s, v.rows, RowLines::ALL)));
            list.push(Block::Choice(choices(
                s,
                GroupId::ColsLine,
                l::COLS_LINE,
                ColumnLines::ALL,
                Some(&v.columns),
                |s, x| s.apply(Change::Columns(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::Pattern,
                l::PATTERN,
                Pattern::ALL,
                v.pattern.as_ref(),
                |s, x| s.apply(Change::Pattern(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::LineShade,
                l::LINE_SHADE,
                Shade::ALL,
                v.line_shade.as_ref(),
                |s, x| s.apply(Change::LineShade(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::Edge,
                l::EDGE,
                Edge::ALL,
                Some(&v.edge),
                |s, x| s.apply(Change::Edge(x)),
            )));
            list.push(Block::Choice(choices(
                s,
                GroupId::Stroke,
                l::STROKE,
                Stroke::ALL,
                v.stroke.as_ref(),
                |s, x| s.apply(Change::Stroke(x)),
            )));
        }
        Part::Pinned => {
            list.push(Block::Choice(choices(
                s,
                GroupId::Accent,
                l::ACCENT,
                Accent::ALL,
                Some(&s.pinned_fill),
                |s, x| s.pinned_fill = x,
            )));
            list.push(Block::Text(Box::new(text(s, Role::Pinned))));
        }
        Part::Total => {
            list.push(Block::Choice(choices(
                s,
                GroupId::Accent,
                l::ACCENT,
                Accent::ALL,
                Some(&s.total_fill),
                |s, x| s.total_fill = x,
            )));
            list.push(Block::Text(Box::new(text(s, Role::Total))));
            list.push(Block::Choice(choices(
                s,
                GroupId::TotalLine,
                l::TOTAL_LINE,
                TotalLine::ALL,
                Some(&v.total_line),
                |s, x| s.apply(Change::TotalLine(x)),
            )));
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
        .find(|g| g.id == GroupId::Font && g.role == role)
    {
        let inherited = g.follows_parent();
        for o in g.options.into_iter().filter(|o| matches(&o.label)) {
            let link = o.id == OptionId::Link;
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
    let mut exact = entries.iter().filter(|e| e.name.to_lowercase() == query);
    let entry = exact
        .next()
        .or_else(|| (entries.len() == 1).then(|| &entries[0]))?;
    exact.next().is_none().then(|| entry.style.clone())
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
fn text(s: &Style, role: Role) -> TextBlock {
    let (t, own) = match role {
        Role::Header => (s.head.clone(), None),
        Role::Row => (s.row.clone(), None),
        Role::Number => (s.number.resolve(&s.row), Some(&s.number)),
        Role::Pinned => (s.pinned.resolve(&s.head), Some(&s.pinned)),
        Role::Total => (s.total.resolve(&s.head), Some(&s.total)),
    };
    let link = own.map(|o| {
        let mut style = s.clone();
        *linked(&mut style, role).expect("linked role") = Overrides::default();
        Group {
            id: if role == Role::Number {
                GroupId::Numbers
            } else {
                GroupId::Text
            },
            label: if role == Role::Number {
                l::NUMBERS
            } else {
                l::TEXT
            },
            options: vec![OptionView {
                id: OptionId::Link,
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
        }
    });
    // A linked field follows later parent changes independently of the others.
    macro_rules! field {
        ($name:ident,$id:expr,$labels:expr,$values:expr) => {{
            let mut group = choices(s, $id, $labels, $values, Some(&t.$name), |s, x| {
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
                    id: OptionId::Link,
                    enabled: true,
                    label: l::LINK.into(),
                    selected: o.$name.is_none(),
                    style,
                });
            }
            group.role = Some(role);
            group
        }};
    }
    let font = field!(font, GroupId::Font, l::FONTS, &FONTS);
    let weight = field!(weight, GroupId::Weight, l::WEIGHT, Weight::ALL);
    let mut switches = Vec::new();
    for (switch, label, selected) in [
        (Toggle::Bold, l::BOLD, t.weight.value() >= 600),
        (Toggle::Italic, l::ITALIC, t.italic),
        (Toggle::Underline, l::UNDERLINE, t.underline),
    ] {
        let mut style = s.clone();
        toggle(&mut style, role, switch);
        switches.push(OptionView {
            id: OptionId::Value(switch as usize),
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
            id: OptionId::Link,
            enabled: true,
            label: l::LINK.into(),
            selected: o.weight.is_none() && o.italic.is_none() && o.underline.is_none(),
            style,
        });
    }
    let switches = Group {
        id: GroupId::Style,
        label: l::STYLE,
        options: switches,
        step: None,
        role: Some(role),
    };
    let sizes = [
        t.size.saturating_sub(1).max(10),
        t.size,
        (t.size + 1).min(18),
    ];
    let mut size = field!(
        size,
        GroupId::Size,
        (l::SIZE, &[l::LESS, "", l::MORE]),
        &sizes
    );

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
    let case = field!(case, GroupId::Case, l::CASE, Case::ALL);
    let ink = field!(ink, GroupId::Ink, l::INK, Ink::ALL);
    // Row text and numbers supply the alignment that "Column" follows.
    let alignments = match role {
        Role::Row | Role::Number | Role::Pinned | Role::Total => {
            &[Align::Left, Align::Center, Align::Right][..]
        }
        Role::Header => Align::ALL,
    };
    let align = field!(align, GroupId::Align, l::ALIGN, alignments);
    let numbers = (role == Role::Number).then(|| {
        let mut marks = choices(
            s,
            GroupId::Marks,
            l::MARKS,
            Numbers::ALL,
            Some(&s.numbers),
            |s, x| s.numbers = x,
        );
        marks.role = Some(Role::Number);

        let mut decimals = choices(
            s,
            GroupId::Places,
            l::PLACES,
            Places::ALL,
            Some(&s.places),
            |s, x| s.places = x,
        );
        decimals.role = Some(Role::Number);
        decimals.step = Some(Step::Places);

        NumberControls {
            marks,
            places: decimals,
        }
    });
    TextBlock {
        role,
        link,
        font,
        weight,
        switches,
        size,
        case,
        ink,
        align,
        numbers,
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
pub fn reset_set(s: &Style, base: &Style, part: Part, id: GroupId) -> Option<Style> {
    let mut next = s.clone();
    difference(s, base, part, Some((id, &mut next))).then_some(next)
}

pub fn changed(s: &Style, base: &Style, part: Part) -> bool {
    difference(s, base, part, None)
}

// One field list drives both the part dot and each reset command.
fn difference(
    s: &Style,
    base: &Style,
    part: Part,
    mut reset: Option<(GroupId, &mut Style)>,
) -> bool {
    macro_rules! fields {
        ($($p:pat => {$($id:ident)|+: $($field:ident $(.$sub:ident)?),+}),+ $(,)?) => {{
            $(
                if matches!(part,$p) && reset.as_ref().is_none_or(|(id,_)| matches!(id,$(GroupId::$id)|+))
                    && ($(s.$field$(.$sub)? != base.$field$(.$sub)?)||+) {
                    if let Some((_,next))=&mut reset {$(next.$field$(.$sub)?=base.$field$(.$sub)?.clone();)+}
                    return true;
                }
            )+
        }};
    }
    if part == Part::Table && s.common_font().is_some() {
        fields!(Part::Table=>{Font:head.font,row.font,number.font,total.font,pinned.font});
    }
    fields!(
        Part::Table => {Surface: surface},
        Part::Table => {Pieces: pieces},
        Part::Table => {Corners: corners},
        Part::Header => {HeadFill: header},
        Part::Header => {HeadLine: header_line},
        Part::Header => {Text: head},
        Part::Rows => {Fill: fill},
        Part::Rows => {FillShade: fill_shade},
        Part::Rows => {Text: row},
        Part::Rows => {Numbers: number, numbers, places},
        Part::Lines => {RowsLine: rows},
        Part::Lines => {ColsLine: columns},
        Part::Lines => {Pattern: pattern},
        Part::Lines => {LineShade: line_shade},
        Part::Lines => {Edge | Stroke: edge, stroke},
        Part::Pinned => {Accent: pinned_fill},
        Part::Pinned => {Text: pinned},
        Part::Total => {Accent: total_fill},
        Part::Total => {TotalLine: total_line},
        Part::Total => {Text: total},
    );
    false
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

#[test]
fn reordered_row_lines_keep_their_commands_labels_and_reset() {
    let base = Style {
        rows: RowLines::None,
        ..Style::default()
    };
    let values: Vec<_> = RowLines::ALL.iter().rev().copied().collect();
    let group = row_lines(&base, base.rows, &values);
    assert_eq!(group.options.len(), l::ROWS_LINE.1.len());
    for (i, &rows) in [RowLines::None, RowLines::All, RowLines::Fifth]
        .iter()
        .enumerate()
    {
        let opt = group
            .options
            .iter()
            .find(|o| o.id == OptionId::RowsLine(rows))
            .expect("row option");
        assert_eq!(opt.label, l::ROWS_LINE.1[i]);
        assert_eq!(opt.style.rows, rows);
        let restored = Style::decode(&opt.style.encode().expect("valid")).expect("reopen");
        assert_eq!(changed(&restored, &base, Part::Lines), rows != base.rows);
        assert_eq!(
            reset_set(&restored, &base, Part::Lines, GroupId::RowsLine).unwrap_or(restored),
            base
        );
    }
}

#[test]
fn projected_text_controls_are_complete_and_inheritance_is_order_independent() {
    let mut s = Style::default();
    s.head.align = Align::Column;
    for (part, roles) in [
        (Part::Header, &[Role::Header][..]),
        (Part::Rows, &[Role::Row, Role::Number]),
        (Part::Pinned, &[Role::Pinned]),
        (Part::Total, &[Role::Total]),
    ] {
        let mut seen = Vec::new();
        for b in blocks(&s, part) {
            let Block::Text(mut t) = b else { continue };
            seen.push(t.role);
            assert_eq!(t.numbers.is_some(), t.role == Role::Number);
            assert_eq!(
                t.align.options.iter().any(|o| o.id == OptionId::Value(3)),
                t.role == Role::Header
            );
            if t.link.is_some() {
                t.align.options.reverse();
                assert!(t.align.follows_parent());
                if t.role != Role::Number {
                    assert_eq!(resolved(&s, t.role).align, Align::Column);
                }
            }
        }
        assert_eq!(seen, roles);
    }
    s.number.weight = Some(s.row.weight);
    assert!(changed(
        &s,
        &Style {
            head: s.head.clone(),
            ..Style::default()
        },
        Part::Rows
    ));
    let g = groups(&s, Part::Rows)
        .into_iter()
        .find(|g| g.role == Some(Role::Number) && g.id == GroupId::Style)
        .expect("switches");
    assert!(!g.follows_parent() && !g.inactive());
}
