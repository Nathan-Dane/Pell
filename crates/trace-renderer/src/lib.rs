//! Independent, windowless cell output for adapter tests. Cells retain the
//! occurrence they actually painted. Clipped content cannot receive clicks.
use pell_interface::{
    Event, Frame, FrameId, Id, Role, Update, WindowPort,
    layout::{Area, Part},
};

const MAX_CELLS: usize = 512 * 512;

#[derive(Clone, Debug, PartialEq)]
pub struct Semantic {
    pub id: Id,
    pub name: String,
    pub description: Option<String>,
    pub role: Role,
    pub enabled: bool,
    pub bounds: Area,
}

pub struct Screen {
    stamp: FrameId,
    width: usize,
    cells: Vec<(char, Option<Id>)>,
    pub nodes: Vec<Semantic>,
    pub focus: Option<Id>,
}

impl Screen {
    pub fn paint<I>(
        frame: &Frame<I>,
        width: usize,
        height: usize,
        rows: &[f32],
        caption: f32,
    ) -> Option<Self> {
        let size = width.checked_mul(height)?;
        if size == 0 || size > MAX_CELLS || rows.len() != frame.rows.len() {
            return None;
        }
        let mut screen = Self {
            stamp: frame.id,
            width,
            cells: vec![(' ', None); size],
            nodes: Vec::new(),
            focus: frame.focus,
        };
        let areas = frame.boxes(width as f32, rows, caption);
        for (part, bounds) in frame.parts.iter().zip(areas) {
            let (id, label) = match part {
                Part::Rule => (None, "─"),
                Part::Caption => (None, frame.caption.as_deref()?),
                Part::Item(id) => {
                    let row = &frame.rows[frame.index(id)?];
                    screen.nodes.push(Semantic {
                        id: row.id,
                        name: row.name.clone(),
                        description: row.description.clone(),
                        role: row.role,
                        enabled: row.enabled,
                        bounds,
                    });
                    (Some(row.id), row.name.as_str())
                }
            };
            let x = bounds.left as usize;
            let y = bounds.top as usize;
            let right = ((bounds.left + bounds.width) as usize).min(width);
            let bottom = ((bounds.top + bounds.height) as usize).min(height);
            for line in y..bottom {
                let mut chars = label.chars();
                for col in x..right {
                    let glyph = if matches!(part, Part::Rule) {
                        '─'
                    } else if line == y {
                        chars.next().unwrap_or(' ')
                    } else {
                        ' '
                    };
                    screen.cells[line * width + col] = (glyph, id);
                }
            }
        }
        Some(screen)
    }

    pub fn line(&self, y: usize) -> Option<String> {
        self.cells
            .chunks(self.width)
            .nth(y)
            .map(|row| row.iter().map(|cell| cell.0).collect())
    }

    pub fn click<I>(&self, port: &mut dyn WindowPort<I>, x: usize, y: usize) -> Update {
        let Some(id) = self
            .cells
            .chunks(self.width)
            .nth(y)
            .and_then(|row| row.get(x))
            .and_then(|cell| cell.1)
        else {
            return Update::Ignored;
        };
        if port.input(self.stamp, Event::Press(id)) != Update::Consumed {
            return Update::Ignored;
        }
        port.input(self.stamp, Event::Release(id))
    }

    pub fn key<I>(&self, port: &mut dyn WindowPort<I>, key: &str, shift: bool) -> Update {
        port.input(
            self.stamp,
            Event::Key {
                key,
                shift,
                repeat: false,
            },
        )
    }

    pub fn accessible<I>(&self, port: &mut dyn WindowPort<I>, index: usize) -> Update {
        let Some(node) = self.nodes.get(index) else {
            return Update::Ignored;
        };
        port.input(self.stamp, Event::Accessible(node.id))
    }
}
