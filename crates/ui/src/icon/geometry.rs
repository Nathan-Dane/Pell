//! Exact outlines of the icons, without any drawing library.
//!
//! Each icon has one drawing function, which every size and weight goes
//! through. It returns only the marks to paint. A gap, hole or cutout is a place
//! where nothing is drawn, so an icon never needs to know the color behind it.
mod controls;
mod decisions;
mod documents;
mod files;
mod markdown;
mod menu;
mod path;
mod table;
#[cfg(test)]
mod tests;

pub(super) use path::{Point, Step};

use path::{Path, at, round};
use pell_design::appearance::{CONTROL_ICON_SIZES, ICON_SIZES, ICON_WEIGHT};
use pell_views::icon::Icon;

/// How an icon is drawn. Every icon needs an entry here to compile.
fn master(icon: Icon) -> (Family, fn(&Grid) -> Drawing) {
    use Family::{Control, Symbol};
    match icon {
        Icon::Sidebar => (Symbol, files::sidebar),
        Icon::SidebarFull => (Symbol, files::sidebar_full),
        Icon::SidebarRestore => (Symbol, files::sidebar_restore),
        Icon::Folder => (Symbol, files::folder),
        Icon::FolderOpen => (Symbol, files::folder_open),
        Icon::FolderBrowse => (Symbol, files::folder_browse),
        Icon::FolderEnter => (Symbol, files::folder_enter),
        Icon::FolderWarning => (Symbol, files::folder_warning),
        Icon::FolderNew => (Symbol, files::folder_new),
        Icon::Search => (Symbol, files::search),
        Icon::Sort => (Symbol, files::sort),
        Icon::Link => (Symbol, files::link),
        Icon::Unavailable => (Symbol, files::unavailable),
        Icon::MoveTo => (Symbol, move_to),
        Icon::CopyPath => (Symbol, copy_path),
        Icon::CopyRelativePath => (Symbol, copy_relative_path),
        Icon::Reveal => (Symbol, reveal),
        Icon::CollapseAll => (Symbol, collapse_all),
        Icon::ShowInFiles => (Symbol, show_in_files),
        Icon::File => (Symbol, files::file),
        Icon::FileOther => (Symbol, files::file_other),
        Icon::Table => (Symbol, files::table),
        Icon::Data => (Symbol, files::data),
        Icon::Log => (Symbol, files::log),
        Icon::Config => (Symbol, files::config),
        Icon::Code => (Symbol, files::code),
        Icon::Image => (Symbol, files::image),
        Icon::NewNote => (Symbol, documents::new_note),
        Icon::OpenFile => (Symbol, documents::open_file),
        Icon::Save => (Symbol, documents::save),
        Icon::SaveAs => (Symbol, documents::save_as),
        Icon::FileDetails => (Symbol, documents::file_details),
        Icon::FileMarked => (Symbol, documents::file_marked),
        Icon::FileChanged => (Symbol, documents::file_changed),
        Icon::FileMissing => (Symbol, documents::file_missing),
        Icon::Copy => (Symbol, documents::copy),
        Icon::Replace => (Symbol, documents::replace),
        Icon::Lock => (Symbol, documents::lock),
        Icon::Disk => (Symbol, documents::disk),
        Icon::Undo => (Symbol, documents::undo),
        Icon::Redo => (Symbol, documents::redo),
        Icon::Edit => (Symbol, documents::edit),
        Icon::EditCopy => (Symbol, documents::edit_copy),
        Icon::Source => (Symbol, documents::source),
        Icon::NoteView => (Symbol, documents::note_view),
        Icon::Outline => (Symbol, documents::outline),
        Icon::TextDetails => (Symbol, documents::text_details),
        Icon::Wrap => (Symbol, documents::wrap),
        Icon::ZoomIn => (Symbol, files::zoom_in),
        Icon::ZoomOut => (Symbol, files::zoom_out),
        Icon::ZoomReset => (Symbol, files::zoom_reset),
        Icon::Results => (Symbol, documents::results),
        Icon::HeaderRow => (Symbol, table::header_row),
        Icon::PinColumns => (Symbol, table::pin_columns),
        Icon::TotalRow => (Symbol, table::total_row),
        Icon::CompactSpacing => (Symbol, table::compact_spacing),
        Icon::SortRows => (Symbol, table::sort_rows),
        Icon::SortAscending => (Symbol, table::sort_ascending),
        Icon::SortDescending => (Symbol, table::sort_descending),
        Icon::RowsAndColumns => (Symbol, menu::rows_and_columns),
        Icon::CellCut => (Symbol, menu::cut),
        Icon::CellCopy => (Symbol, menu::copy),
        Icon::CellPaste => (Symbol, menu::paste),
        Icon::CellClear => (Symbol, menu::clear),
        Icon::AddAbove => (Symbol, menu::above),
        Icon::AddBelow => (Symbol, menu::below),
        Icon::AddLeft => (Symbol, menu::left),
        Icon::AddRight => (Symbol, menu::right),
        Icon::TableDelete => (Symbol, menu::delete),
        Icon::RenameColumn => (Symbol, menu::rename),
        Icon::ColumnSort => (Symbol, menu::sort),
        Icon::ColumnWidth => (Symbol, menu::width),
        Icon::FitColumn => (Symbol, menu::fit),
        Icon::ResetWidth => (Symbol, menu::reset),
        Icon::FileOrder => (Control, menu::file),
        Icon::OrderUp => (Control, menu::up),
        Icon::OrderDown => (Control, menu::down),
        Icon::Narrower => (Control, menu::less),
        Icon::Wider => (Control, menu::more),
        Icon::Filter => (Symbol, table::filter),
        Icon::Heading => (Symbol, markdown::heading),
        Icon::Bold => (Symbol, markdown::bold),
        Icon::Italic => (Symbol, markdown::italic),
        Icon::Strike => (Symbol, markdown::strike),
        Icon::Highlight => (Symbol, markdown::highlight),
        Icon::Quote => (Symbol, markdown::quote),
        Icon::List => (Symbol, markdown::list),
        Icon::Task => (Symbol, markdown::task),
        Icon::Columns => (Symbol, markdown::columns),
        Icon::Actions => (Symbol, decisions::actions),
        Icon::Tabs => (Symbol, decisions::tabs),
        Icon::Recent => (Symbol, decisions::recent),
        Icon::Back => (Symbol, decisions::back),
        Icon::More => (Symbol, decisions::more),
        Icon::Pin => (Symbol, decisions::pin),
        Icon::Unpin => (Symbol, decisions::unpin),
        Icon::Light => (Symbol, decisions::light),
        Icon::Dark => (Symbol, decisions::dark),
        Icon::Home => (Symbol, decisions::home),
        Icon::Space => (Symbol, decisions::space),
        Icon::Branch => (Symbol, decisions::branch),
        Icon::Settings => (Symbol, decisions::settings),
        Icon::Permission => (Symbol, decisions::permission),
        Icon::Trash => (Symbol, decisions::trash),
        Icon::Leave => (Symbol, decisions::leave),
        Icon::Warning => (Symbol, decisions::warning),
        Icon::Info => (Symbol, decisions::info),
        Icon::Saved => (Symbol, decisions::saved),
        Icon::Compare => (Symbol, decisions::compare),
        Icon::Restore => (Symbol, decisions::restore),
        Icon::Reset => (Symbol, decisions::reset),
        Icon::Retry => (Symbol, decisions::retry),
        Icon::Loading => (Symbol, decisions::loading),
        Icon::ChevronDown => (Control, controls::chevron_down),
        Icon::ChevronUp => (Control, controls::chevron_up),
        Icon::ChevronRight => (Control, controls::chevron_right),
        Icon::ChevronLeft => (Control, controls::chevron_left),
        Icon::Close => (Control, controls::close),
        Icon::Check => (Control, controls::check),
        Icon::Plus => (Control, controls::plus),
        Icon::Minus => (Control, controls::minus),
        Icon::Dot => (Control, controls::dot),
        Icon::Attention => (Control, controls::attention),
        Icon::Selection => (Control, controls::selection),
    }
}

/// The side of the square an icon is drawn for, in logical pixels.
pub(crate) fn side(icon: Icon, size: IconSize) -> f32 {
    master(icon).0.side(size)
}

/// Whether an icon belongs to the small controls, such as arrows and ticks.
pub(super) fn is_control(icon: Icon) -> bool {
    master(icon).0 == Family::Control
}

/// The marks to paint in a square of [`side`] logical pixels.
pub(super) fn drawing(icon: Icon, size: IconSize, weight: IconWeight) -> Drawing {
    let (family, draw) = master(icon);
    draw(&Grid::new(family.side(size), family.stroke(size, weight)))
}

/// An optical size. Each has its own drawing, so never scale one into another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconSize {
    Small,
    Medium,
    Large,
}

#[cfg(test)]
impl IconSize {
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
}

/// Small controls are drawn smaller and heavier than the other icons, so both
/// look equally strong beside the same text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Symbol,
    Control,
}

impl Family {
    fn side(self, size: IconSize) -> f32 {
        let [small, medium, large] = match self {
            Self::Symbol => ICON_SIZES,
            Self::Control => CONTROL_ICON_SIZES,
        };
        match size {
            IconSize::Small => small,
            IconSize::Medium => medium,
            IconSize::Large => large,
        }
    }

    /// The main line's width. Weights between two of these are in proportion.
    fn stroke(self, size: IconSize, weight: IconWeight) -> f32 {
        let [light, regular, bold] = match (self, size) {
            (Self::Symbol, IconSize::Small) => [1.55, 1.85, 2.15],
            (Self::Symbol, IconSize::Medium) => [1.75, 2., 2.35],
            (Self::Symbol, IconSize::Large) => [2.4, 2.8, 3.2],
            (Self::Control, IconSize::Small) => [1.7, 2., 2.3],
            (Self::Control, IconSize::Medium) => [1.875, 2.25, 2.625],
            (Self::Control, IconSize::Large) => [2.125, 2.5, 3.],
        };
        let step = (weight.0 - 600.) / 100.;
        if step <= 0. {
            regular + (regular - light) * step
        } else {
            regular + (bold - regular) * step
        }
    }
}

/// A weight on the scale fonts use. Lighter lines fade and heavier ones close
/// the small gaps, so it stays between 500 and 700.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct IconWeight(f32);

impl IconWeight {
    /// The nearest supported weight. Anything that is not a number is the usual one.
    pub fn new(weight: f32) -> Self {
        if weight.is_nan() {
            Self(ICON_WEIGHT)
        } else {
            Self(weight.clamp(500., 700.))
        }
    }
}

/// One set of lines with the same width, round ends and round corners. Paint it
/// as a single path so touching lines do not darken each other.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stroke {
    pub width: f32,
    pub steps: Vec<Step>,
}

/// Every mark of an icon, all in one ink. The strokes and the filled shapes
/// never touch one another.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Drawing {
    pub strokes: Vec<Stroke>,
    /// Closed shapes that fill alike under either fill rule.
    pub filled: Vec<Step>,
}

impl Drawing {
    fn lines(grid: &Grid, path: Path) -> Self {
        Self::lines_at(grid.w, path)
    }

    fn lines_at(width: f32, path: Path) -> Self {
        Self {
            strokes: vec![Stroke {
                width,
                steps: path.finish(),
            }],
            filled: Vec::new(),
        }
    }

    fn shapes(path: Path) -> Self {
        Self {
            strokes: Vec::new(),
            filled: path.finish(),
        }
    }

    /// Finer lines inside the main ones, clear of them on every side.
    fn with_inner(mut self, width: f32, path: Path) -> Self {
        self.strokes.push(Stroke {
            width,
            steps: path.finish(),
        });
        self
    }

    fn with_dot(mut self, x: f32, y: f32, radius: f32) -> Self {
        self.filled.extend(Path::new().ring(x, y, radius).finish());
        self
    }
}

/// The measures a drawing is built from. Outer lines stay about one pixel inside
/// the square at every weight, so mostly the inside of an icon changes with it.
struct Grid {
    /// The square's side.
    s: f32,
    /// The main line's width.
    w: f32,
    /// A sixteenth of the side.
    u: f32,
    /// The centers of the first and last line, and the middle.
    a: f32,
    b: f32,
    c: f32,
    /// The usual corner radius.
    r: f32,
}

impl Grid {
    fn new(s: f32, w: f32) -> Self {
        let a = 1. + w / 2.;
        Self {
            s,
            w,
            u: s / 16.,
            a,
            b: s - a,
            c: s / 2.,
            r: s / 8.,
        }
    }

    /// The value for this size among those of the 16, 18 and 24 px drawings.
    fn by_size<T: Copy>(&self, [small, medium, large]: [T; 3]) -> T {
        if self.s < 17. {
            small
        } else if self.s < 20. {
            medium
        } else {
            large
        }
    }
}

/// An arrow into the open side of another place.
fn move_to(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let open = c + 0.4 * u;
    let path = Path::new().arrow(a, c, c + 1.7 * u, c, 2.9 * u).open(&[
        at(open, a),
        round(b, a, g.r),
        round(b, b, g.r),
        at(open, b),
    ]);
    Drawing::lines(g, path)
}

/// A square around the slash of a path, which leans this far from the middle.
fn path_square(g: &Grid, middle: f32) -> Path {
    let (a, b, c, u, r) = (g.a, g.b, g.c, g.u, g.r);
    Path::new()
        .polygon(&[
            round(a, a, r),
            round(b, a, r),
            round(b, b, r),
            round(a, b, r),
        ])
        .line(middle - 1.2 * u, c + 2.7 * u, middle + 1.2 * u, c - 2.7 * u)
}

fn copy_path(g: &Grid) -> Drawing {
    Drawing::lines(g, path_square(g, g.c))
}

/// The dot is the folder that the path starts from.
fn copy_relative_path(g: &Grid) -> Drawing {
    let (c, u) = (g.c, g.u);
    Drawing::lines(g, path_square(g, c + 1.4 * u)).with_dot(c - 2.8 * u, c + 2.7 * u, 0.52 * g.w)
}

/// An arrow out of the open corner of a box.
fn reveal(g: &Grid) -> Drawing {
    let (a, b, c, u, r) = (g.a, g.b, g.c, g.u, g.r);
    let path = Path::new()
        .open(&[at(c + 2. * u, a), at(b, a), at(b, c - 2. * u)])
        .line(b, a, c + 0.3 * u, c - 0.3 * u)
        .open(&[
            at(c - 1.8 * u, a + u),
            round(a, a + u, r),
            round(a, b, r),
            round(b - u, b, r),
            at(b - u, c + 1.8 * u),
        ]);
    Drawing::lines(g, path)
}

/// Everything above and below folds towards one line.
fn collapse_all(g: &Grid) -> Drawing {
    let (a, b, c) = (g.a, g.b, g.c);
    let reach = 3.1 * g.u;
    let path = Path::new()
        .open(&[at(c - reach, a), at(c, a + reach), at(c + reach, a)])
        .open(&[at(c - reach, b), at(c, b - reach), at(c + reach, b)])
        .line(a, c, b, c);
    Drawing::lines(g, path)
}

/// A sight over one place, open in the middle.
fn show_in_files(g: &Grid) -> Drawing {
    let (a, b, c, u) = (g.a, g.b, g.c, g.u);
    let (near, far) = (c - 4.5 * u, c + 4.5 * u);
    let path = Path::new()
        .ring(c, c, 4. * u)
        .line(c, a, c, near)
        .line(c, far, c, b)
        .line(a, c, near, c)
        .line(far, c, b, c);
    Drawing::lines(g, path)
}
