//! Composes the visible content from one projection. Everything here paints
//! from samples. The owner connects input to the finished controls.
use super::*;
use pell_views::preferences::{GroupId, PageId, PreviewKind};

/// Connects a finished face to its owner. The panel attaches the current
/// offer, focus and pointer. A face without an offer stays inert.
pub(super) trait Ports {
    fn mount(&self, target: Target, face: Stateful<Div>) -> Stateful<Div>;
    fn explain(&self, row: RowId, icon: Stateful<Div>) -> Stateful<Div>;
    /// Text outside every control has nothing to connect.
    fn text(&self, face: Stateful<Div>) -> Stateful<Div> {
        face
    }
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
    Page(PageId, &'static str),
    Heading(GroupId, &'static str),
    Explanation(GroupId, &'static str),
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
            blocks.push(Block::Page(section.page, section.name));
        }
        for group in &section.groups {
            blocks.extend(group.heading.map(|name| Block::Heading(group.id, name)));
            blocks.extend(
                group
                    .description
                    .map(|text| Block::Explanation(group.id, text)),
            );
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

    pub fn example(&self, kind: PreviewKind, height: f32, w: &Window) -> gpui::AnyElement {
        match kind {
            PreviewKind::Workspace => self.preview(w, height).into_any_element(),
        }
    }

    /// The owner supplies the example, which alone needs a window to paint.
    pub fn block(
        &self,
        block: Block<'_>,
        example: impl FnOnce(PreviewKind, f32) -> gpui::AnyElement,
    ) -> gpui::AnyElement {
        let p = self.palette();
        let heading = |id: String, name| {
            let base = div()
                .id(gpui::SharedString::from(id))
                .flex_none()
                .mt(px(12.))
                .text_color(rgb(p.quiet))
                .font_weight(FontWeight::SEMIBOLD);
            self.ports
                .text(accessibility::heading(base, self.view, name))
                .into_any_element()
        };
        match block {
            Block::Preview(kind, height) => example(kind, height),
            Block::Empty(message) => {
                let base = div()
                    .id("settings-empty")
                    .py(px(20.))
                    .text_color(rgb(p.quiet));
                self.ports
                    .text(accessibility::text(base, self.view, message))
                    .into_any_element()
            }
            Block::Page(id, name) => heading(format!("settings-results-{id:?}"), name),
            Block::Heading(id, name) => heading(format!("settings-group-{id:?}"), name),
            Block::Explanation(id, text) => {
                let base = div()
                    .id(gpui::SharedString::from(format!(
                        "settings-explanation-{id:?}"
                    )))
                    .flex_none()
                    .mt(px(2.))
                    .text_color(rgb(p.quiet));
                self.ports
                    .text(accessibility::text(base, self.view, text))
                    .into_any_element()
            }
            Block::Row(row) => self.row(row).into_any_element(),
        }
    }
}
