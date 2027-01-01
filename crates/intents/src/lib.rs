//! Semantic declarations only. Actions stay with the owner, separate from
//! occurrence identity, translated names and icon tokens.

pub type Id = &'static str;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry<A, I> {
    pub id: Id,
    pub action: A,
    pub label: String,
    pub description: Option<String>,
    pub icon: Option<I>,
    pub enabled: bool,
    pub checked: Option<bool>,
}

impl<A, I> Entry<A, I> {
    pub fn new(id: Id, action: A, label: impl Into<String>, icon: Option<I>) -> Self {
        Self {
            id,
            action,
            label: label.into(),
            icon,
            enabled: true,
            checked: None,
            description: None,
        }
    }

    fn map<B>(self, f: impl FnOnce(A) -> B) -> Entry<B, I> {
        Entry {
            id: self.id,
            action: f(self.action),
            label: self.label,
            icon: self.icon,
            description: self.description,
            enabled: self.enabled,
            checked: self.checked,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Adjustment<A> {
    pub value: i32,
    pub decrease: Option<A>,
    pub increase: Option<A>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Node<A, I> {
    Command(Entry<A, I>),
    Group(Vec<Self>),
    Caption(String),
    Branch(Entry<A, I>, Vec<Self>),
    Quantity(Entry<A, I>, Adjustment<A>),
}

impl<A, I> Node<A, I> {
    /// Compose smaller declarations without giving their authors a dispatcher.
    pub fn map<B>(self, mut f: impl FnMut(A) -> B) -> Node<B, I> {
        self.map_with(&mut f)
    }

    fn map_with<B>(self, f: &mut impl FnMut(A) -> B) -> Node<B, I> {
        match self {
            Self::Command(e) => Node::Command(e.map(f)),
            Self::Caption(title) => Node::Caption(title),
            Self::Group(group) => Node::Group(group.into_iter().map(|n| n.map_with(f)).collect()),
            Self::Branch(e, group) => Node::Branch(
                e.map(&mut *f),
                group.into_iter().map(|n| n.map_with(f)).collect(),
            ),
            Self::Quantity(e, q) => Node::Quantity(
                e.map(&mut *f),
                Adjustment {
                    value: q.value,
                    decrease: q.decrease.map(&mut *f),
                    increase: q.increase.map(f),
                },
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Cancel,
    Execute,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Surface<A, I> {
    Menu(Vec<Node<A, I>>),
    Decision([(Purpose, Entry<A, I>); 2]),
}
