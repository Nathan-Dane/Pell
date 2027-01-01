//! Common menu and decision conventions. No feature or renderer imports.
pub mod layout;
mod policy;
use layout::{Area, Part};
pub use pell_intents::{Adjustment, Entry, Id, Node, Purpose, Surface};
pub use policy::{Interaction, MAX_NODES, Transition};

/// A new mount or level invalidates every event captured against the old one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameId(u64);

impl FrameId {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .expect("frame identity exhausted"),
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Command,
    Radio(bool),
    Branch,
    Quantity {
        value: i32,
        decrease: bool,
        increase: bool,
    },
    Button(Purpose),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Row<I> {
    pub id: Id,
    pub name: String,
    pub description: Option<String>,
    pub icon: Option<I>,
    pub enabled: bool,
    pub role: Role,
}

/// The renderer sees only this level. No command or mutable target is included.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Frame<I> {
    pub id: FrameId,
    pub parent: Option<Id>,
    pub caption: Option<String>,
    pub parts: Vec<Part<Id>>,
    pub rows: Vec<Row<I>>,
    pub focus: Option<Id>,
}

impl<I> Frame<I> {
    pub fn index(&self, id: Id) -> Option<usize> {
        self.rows.iter().position(|row| row.id == id)
    }

    /// The same logical boxes drive native placement, hit testing and cell clipping.
    pub fn boxes(&self, width: f32, heights: &[f32], caption: f32) -> Vec<Area> {
        if self
            .rows
            .first()
            .is_some_and(|r| matches!(r.role, Role::Button(_)))
        {
            return layout::decision(width, heights.iter().copied().fold(0., f32::max)).to_vec();
        }
        layout::layout(&self.parts, heights, caption, width)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Invalid {
    DuplicateId,
    MissingName,
    Empty,
    Limit,
    Role,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Focus(Id),
    Press(Id),
    Release(Id),
    /// A native activation whose press/release pair the platform already checked.
    Activate(Id),
    Accessible(Id),
    Adjust(Id, bool),
    Key {
        key: &'a str,
        shift: bool,
        repeat: bool,
    },
    Dismiss,
}

impl<'a> Event<'a> {
    pub fn key(key: &'a str) -> Self {
        Self::Key {
            key,
            shift: false,
            repeat: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Update {
    Ignored,
    Consumed,
    Focus(Id),
    Dismiss,
    Requested,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settlement {
    Denied,
    /// The owner refused a stale or single-use command. Close its surface.
    Retired,
    Accepted,
    Value(i32),
}

/// Renderer port. Input never supplies a handler or a grant.
pub trait WindowPort<I> {
    fn frame(&self) -> &Frame<I>;
    fn input(&mut self, frame: FrameId, event: Event<'_>) -> Update;
}

/// Only the window owner takes the typed request and supplies its outcome.
pub trait Window<A, I>: WindowPort<I> {
    fn take_request(&mut self) -> Option<A>;
    fn settle(&mut self, result: Settlement) -> Update;
    fn replace(&mut self, surface: Surface<A, I>) -> Result<Update, Invalid>;
}

pub type Mount<A, I> = fn(Surface<A, I>) -> Result<Box<dyn Window<A, I>>, Invalid>;
