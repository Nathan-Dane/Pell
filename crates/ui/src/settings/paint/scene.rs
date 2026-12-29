//! Composes the visible content from one projection. Everything here paints
//! from samples. The owner connects input to the finished controls.
use super::*;
use pell_views::preferences::{GroupId, PreviewKind};

/// Connects a finished face to its owner. The panel attaches the current
/// offer, focus and pointer. A face without an offer stays inert.
pub(super) trait Ports {
    fn mount(&self, target: Target, face: Stateful<Div>) -> Stateful<Div>;
    fn explain(&self, row: RowId, icon: Stateful<Div>) -> Stateful<Div>;
}

pub(super) struct Scene<'a> {
    pub view: &'a Presentation<'a>,
    pub fit: Layout,
    pub style: Appearance,
    pub values: Settings,
    pub cue: bool,
    pub hint: Option<RowId>,
    pub widths: &'a layout::Widths,
    pub motion: &'a motion::rows::Rows,
    /// How far the example's folders have moved to the top.
    pub grouped: f32,
    pub anchors: &'a Rc<RefCell<Vec<Anchor>>>,
    pub ports: &'a dyn Ports,
}

/// One child of the scrolling body. The index doubles as its scroll position.
pub(super) enum Block<'a> {
    Preview(PreviewKind, f32),
    Empty(&'static str),
    Page(&'static str),
    Heading(GroupId, &'static str),
    Explanation(&'static str),
    Row(&'a Row),
}

pub(super) fn blocks<'a>(view: &Presentation<'a>, fit: Layout) -> Vec<Block<'a>> {
    let mut blocks = Vec::new();
    if let Some((kind, height)) = layout::preview(fit, view) {
        blocks.push(Block::Preview(kind, height));
    }
    blocks.extend(view.empty.map(Block::Empty));
    let mixed = view.selected == Destination::Changed || !view.query.trim().is_empty();
    for section in &view.sections {
        if mixed {
            blocks.push(Block::Page(section.name));
        }
        for group in &section.groups {
            blocks.extend(group.heading.map(|name| Block::Heading(group.id, name)));
            blocks.extend(group.description.map(Block::Explanation));
            blocks.extend(group.rows.iter().copied().map(Block::Row));
        }
    }
    blocks
}

/// The child that contains the focused control.
pub(super) fn focused(blocks: &[Block<'_>], focus: Target) -> Option<usize> {
    let id = row_of(focus)?;
    blocks
        .iter()
        .position(|block| matches!(block, Block::Row(row) if row.id == id))
}

impl Scene<'_> {
    pub fn palette(&self) -> Palette {
        self.style.palette
    }

    pub fn high_contrast(&self) -> bool {
        self.palette().theme.borders == BorderPolicy::HighContrast
    }

    /// The common face of every control, with its name and focus ring.
    pub fn face(&self, target: Target) -> Stateful<Div> {
        let base = line()
            .id(gpui::SharedString::from(format!("settings-{target:?}")))
            .justify_center()
            .rounded(px(7.))
            .min_h(px(30.))
            .border_2()
            .border_color(gpui::transparent_black());
        let Some(label) = self.view.label(target) else {
            return accessibility::passive(base, self.view, target);
        };
        base.role(Role::Button)
            .aria_label(label.to_owned())
            .cursor_pointer()
            .when(self.cue && self.view.focus == target, |b| {
                b.border_color(rgb(self.palette().focus))
            })
    }

    pub fn icon(&self, target: Target, icon: Icon) -> Stateful<Div> {
        let p = self.palette();
        self.ports.mount(
            target,
            self.face(target)
                .w(px(30.))
                .flex_none()
                .hover(|b| b.bg(rgb(p.hover)))
                .child(icon::lead(icon, p.quiet)),
        )
    }

    pub fn block(&self, block: Block<'_>, w: &Window) -> gpui::AnyElement {
        let p = self.palette();
        let heading = || {
            div()
                .flex_none()
                .mt(px(12.))
                .text_color(rgb(p.quiet))
                .font_weight(FontWeight::SEMIBOLD)
        };
        match block {
            Block::Preview(PreviewKind::Workspace, height) => {
                self.preview(w, height).into_any_element()
            }
            Block::Empty(message) => div()
                .py(px(20.))
                .text_color(rgb(p.quiet))
                .child(message)
                .into_any_element(),
            Block::Page(name) => heading().child(name).into_any_element(),
            Block::Heading(id, name) => heading()
                .id(gpui::SharedString::from(format!("settings-group-{id:?}")))
                .role(Role::Heading)
                .aria_label(name)
                .child(gpui::Text::new_inaccessible(name.into()))
                .into_any_element(),
            Block::Explanation(text) => div()
                .flex_none()
                .mt(px(2.))
                .text_color(rgb(p.quiet))
                .child(text)
                .into_any_element(),
            Block::Row(row) => self.row(row).into_any_element(),
        }
    }
}
