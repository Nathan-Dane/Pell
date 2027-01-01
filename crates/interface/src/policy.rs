use super::*;
use std::collections::BTreeMap;

/// Bound both projection and work per navigation event. A submenu is a
/// distinct level. Groups share the enclosing level's traversal.
pub const MAX_NODES: usize = 128;
const MAX_DEPTH: usize = 8;

pub enum Transition<A> {
    Render(Update),
    Invoke(A),
    Adjust(Id, A),
}

#[derive(Clone, Copy)]
enum Binding<A> {
    Command(A),
    Branch,
    Quantity(Adjustment<A>),
}

pub struct Interaction<A, I> {
    levels: BTreeMap<Option<Id>, Frame<I>>,
    bindings: BTreeMap<Id, Binding<A>>,
    path: Vec<Id>,
    pressed: Option<Id>,
    remaining: usize,
}

impl<A: Copy, I> Interaction<A, I> {
    pub fn new(surface: Surface<A, I>) -> Result<Self, Invalid> {
        let mut menu = Self {
            levels: BTreeMap::new(),
            bindings: BTreeMap::new(),
            path: Vec::new(),
            pressed: None,
            remaining: MAX_NODES,
        };
        let mut root = Self::empty(None);
        match surface {
            Surface::Menu(nodes) => menu.project(nodes, &mut root, 0)?,
            Surface::Decision(mut pair) => {
                if pair[0].0 == pair[1].0 {
                    return Err(Invalid::Role);
                }
                if pair[0].0 == Purpose::Execute {
                    pair.swap(0, 1);
                }
                for (purpose, entry) in pair {
                    let action = entry.action;
                    menu.push(
                        &mut root,
                        entry,
                        Role::Button(purpose),
                        Binding::Command(action),
                    )?;
                }
                // A disabled Cancel never makes Execute the implicit default.
                root.focus = root
                    .rows
                    .first()
                    .filter(|row| row.enabled)
                    .map(|row| row.id);
            }
        }
        menu.levels.insert(None, root);
        Ok(menu)
    }

    fn empty(parent: Option<Id>) -> Frame<I> {
        Frame {
            id: FrameId::new(),
            parent,
            caption: None,
            parts: Vec::new(),
            rows: Vec::new(),
            focus: None,
        }
    }

    fn push(
        &mut self,
        frame: &mut Frame<I>,
        e: Entry<A, I>,
        role: Role,
        binding: Binding<A>,
    ) -> Result<(), Invalid> {
        if e.id.is_empty() || e.label.trim().is_empty() {
            return Err(Invalid::MissingName);
        }
        if self.bindings.insert(e.id, binding).is_some() {
            return Err(Invalid::DuplicateId);
        }
        if e.enabled && frame.focus.is_none() {
            frame.focus = Some(e.id);
        }
        frame.parts.push(Part::Item(e.id));
        frame.rows.push(Row {
            id: e.id,
            name: e.label,
            icon: e.icon,
            description: e.description,
            enabled: e.enabled,
            role,
        });
        Ok(())
    }

    fn project(
        &mut self,
        nodes: Vec<Node<A, I>>,
        frame: &mut Frame<I>,
        depth: usize,
    ) -> Result<(), Invalid> {
        if depth > MAX_DEPTH || nodes.len() > self.remaining {
            return Err(Invalid::Limit);
        }
        self.remaining -= nodes.len();
        let before = frame.rows.len();
        let mut group = false;
        for node in nodes {
            let grouped = matches!(node, Node::Group(_));
            if (group || grouped) && frame.rows.len() > before {
                frame.parts.push(Part::Rule);
            }
            group = grouped;
            match node {
                Node::Caption(title) => {
                    if title.trim().is_empty() || frame.caption.replace(title).is_some() {
                        return Err(Invalid::MissingName);
                    }
                    frame.parts.push(Part::Caption);
                }
                Node::Command(e) => {
                    let role = e.checked.map_or(Role::Command, Role::Radio);
                    let action = e.action;
                    self.push(frame, e, role, Binding::Command(action))?;
                }
                Node::Branch(e, children) => {
                    let id = e.id;
                    self.push(frame, e, Role::Branch, Binding::Branch)?;
                    let mut child = Self::empty(Some(id));
                    self.project(children, &mut child, depth + 1)?;
                    self.levels.insert(Some(id), child);
                }
                Node::Group(group) => self.project(group, frame, depth + 1)?,
                Node::Quantity(e, q) => {
                    let role = Role::Quantity {
                        value: q.value,
                        decrease: q.decrease.is_some(),
                        increase: q.increase.is_some(),
                    };
                    self.push(frame, e, role, Binding::Quantity(q))?;
                }
            }
        }
        if frame.rows.len() == before {
            return Err(Invalid::Empty);
        }
        Ok(())
    }

    pub fn frame(&self) -> &Frame<I> {
        &self.levels[&self.path.last().copied()]
    }

    fn current(&mut self) -> &mut Frame<I> {
        self.levels
            .get_mut(&self.path.last().copied())
            .expect("validated level")
    }

    fn enabled(&self, id: Id) -> bool {
        self.frame().rows.iter().any(|r| r.id == id && r.enabled)
    }

    fn focus(&mut self, id: Id) -> Update {
        if !self.enabled(id) {
            return Update::Consumed;
        }
        self.current().focus = Some(id);
        Update::Focus(id)
    }

    fn entered(&mut self) -> Update {
        self.pressed = None;
        self.current().id = FrameId::new();
        self.frame().focus.map_or(Update::Consumed, Update::Focus)
    }

    /// Retire pressed identities even for an equal-length replacement.
    /// Restore a moved trigger by key. A missing branch ends at its live parent.
    pub fn replace(&mut self, surface: Surface<A, I>) -> Result<Update, Invalid> {
        let mut next = Self::new(surface)?;
        for &trigger in &self.path {
            if !next.enabled(trigger) || !next.levels.contains_key(&Some(trigger)) {
                break;
            }
            next.focus(trigger);
            next.path.push(trigger);
        }
        if next.path == self.path
            && let Some(id) = self.frame().focus
        {
            next.focus(id);
        }
        *self = next;
        Ok(self.entered())
    }

    fn back(&mut self) -> Update {
        if let Some(trigger) = self.path.pop() {
            self.focus(trigger);
            self.entered()
        } else {
            Update::Dismiss
        }
    }

    fn activate(&mut self, id: Id) -> Transition<A> {
        if !self.enabled(id) {
            return Transition::Render(Update::Consumed);
        }
        self.focus(id);
        match self.bindings[id] {
            Binding::Command(action) => Transition::Invoke(action),
            Binding::Branch => {
                self.path.push(id);
                Transition::Render(self.entered())
            }
            Binding::Quantity(_) => Transition::Render(Update::Focus(id)),
        }
    }

    fn adjust(&mut self, id: Id, increase: bool) -> Transition<A> {
        if self.enabled(id)
            && let Binding::Quantity(q) = self.bindings[id]
        {
            self.focus(id);
            if let Some(action) = if increase { q.increase } else { q.decrease } {
                return Transition::Adjust(id, action);
            }
        }
        Transition::Render(Update::Consumed)
    }

    fn key(&mut self, key: &str, shift: bool, repeat: bool) -> Transition<A> {
        use Transition::Render;
        use Update::{Consumed, Ignored};
        if key == "escape" && !shift {
            if repeat {
                return Render(Consumed);
            }
            if let Some(cancel) = self.frame().rows.first()
                && cancel.role == Role::Button(Purpose::Cancel)
            {
                return self.activate(cancel.id);
            }
            return Render(self.back());
        }
        if let Some(id) = self.frame().focus
            && !shift
        {
            if matches!(key, "enter" | "space") {
                return if repeat {
                    Render(Consumed)
                } else {
                    self.activate(id)
                };
            }
            match (self.bindings[id], key) {
                (Binding::Quantity(_), "up" | "right") => return self.adjust(id, true),
                (Binding::Quantity(_), "down" | "left") => return self.adjust(id, false),
                (Binding::Branch, "right") if !repeat => return self.activate(id),
                (_, "left") if !self.path.is_empty() => return Render(self.back()),
                _ => {}
            }
        }
        let stops: Vec<_> = self
            .frame()
            .rows
            .iter()
            .filter(|r| r.enabled)
            .map(|r| r.id)
            .collect();
        if stops.is_empty() {
            return Render(Consumed);
        }
        let at = stops.iter().position(|&id| Some(id) == self.frame().focus);
        if layout::step(0, stops.len(), key, shift).is_none() {
            return Render(Ignored);
        }
        let index = at
            .and_then(|i| layout::step(i, stops.len(), key, shift))
            .unwrap_or(if shift || key == "end" {
                stops.len() - 1
            } else {
                0
            });
        Render(self.focus(stops[index]))
    }

    pub fn reduce(&mut self, frame: FrameId, event: Event<'_>) -> Transition<A> {
        if frame != self.frame().id {
            return Transition::Render(Update::Ignored);
        }
        let pressed = self.pressed.take();
        let update = match event {
            Event::Focus(id) => self.focus(id),
            Event::Press(id) => {
                self.pressed = self.enabled(id).then_some(id);
                Update::Consumed
            }
            Event::Release(id) if pressed == Some(id) => return self.activate(id),
            Event::Release(_) => Update::Consumed,
            Event::Activate(id) | Event::Accessible(id) => return self.activate(id),
            Event::Adjust(id, up) => return self.adjust(id, up),
            Event::Key { key, shift, repeat } => return self.key(key, shift, repeat),
            Event::Dismiss => Update::Dismiss,
        };
        Transition::Render(update)
    }

    pub fn settle(&mut self, adjustment: Option<Id>, result: Settlement) -> Update {
        match (adjustment, result) {
            (Some(id), Settlement::Value(next)) => self.confirm_value(id, next),
            (None, Settlement::Accepted | Settlement::Retired) => Update::Dismiss,
            _ => Update::Consumed,
        }
    }

    fn confirm_value(&mut self, id: Id, next: i32) -> Update {
        if let Some(i) = self.frame().index(id)
            && let Role::Quantity { value, .. } = &mut self.current().rows[i].role
        {
            *value = next;
            return self.entered();
        }
        Update::Consumed
    }
}
