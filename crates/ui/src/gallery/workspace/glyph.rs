use gpui::{Canvas, PathBuilder, canvas, point, prelude::*, px};
use pell_views::presentation::gallery_documents::DocumentId;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Close,
    Chevron,
    Previous,
    Next,
    Panel,
    Note,
    Table,
    Leave,
    Trash,
    Ribbon,
    Folder,
}

pub(super) const DOCUMENT_WIDTH: f32 = 16.;

impl Glyph {
    pub(super) fn document(id: DocumentId) -> Self {
        match id {
            DocumentId::TideLog | DocumentId::Inventory => Self::Table,
            _ => Self::Note,
        }
    }

    pub(super) fn size(self) -> f32 {
        match self {
            Self::Close | Self::Chevron | Self::Ribbon => 10.,
            Self::Previous | Self::Next | Self::Panel | Self::Note | Self::Table | Self::Folder => {
                DOCUMENT_WIDTH
            }
            Self::Leave => 24.,
            Self::Trash => 16.,
        }
    }

    pub(super) fn element(self) -> Canvas<()> {
        canvas(
            |_, _, _| (),
            move |bounds, (), window, _| {
                let at = |x, y| bounds.origin + point(px(x), px(y));
                let mut path = PathBuilder::stroke(px(1.35));
                match self {
                    Self::Close => {
                        path.move_to(at(1.2, 1.2));
                        path.line_to(at(8.8, 8.8));
                        path.move_to(at(1.2, 8.8));
                        path.line_to(at(8.8, 1.2));
                    }
                    Self::Folder => {
                        path.move_to(at(1.5, 4.));
                        path.line_to(at(6.5, 4.));
                        path.line_to(at(8., 6.));
                        path.line_to(at(14.5, 6.));
                        path.line_to(at(14.5, 13.));
                        path.line_to(at(1.5, 13.));
                        path.close();
                    }
                    Self::Ribbon => {
                        path.move_to(at(2., 1.));
                        path.line_to(at(8., 1.));
                        path.line_to(at(8., 9.));
                        path.line_to(at(5., 7.));
                        path.line_to(at(2., 9.));
                        path.close();
                    }
                    Self::Chevron => {
                        path.move_to(at(2., 4.));
                        path.line_to(at(5., 7.));
                        path.line_to(at(8., 4.));
                    }
                    Self::Previous | Self::Next => {
                        let (edge, center) = if self == Self::Previous {
                            (10., 6.)
                        } else {
                            (6.5, 10.)
                        };
                        path.move_to(at(4., edge));
                        path.line_to(at(8., center));
                        path.line_to(at(12., edge));
                    }
                    Self::Panel => {
                        path.move_to(at(3.3, 2.7));
                        path.line_to(at(12.7, 2.7));
                        path.line_to(at(14., 4.));
                        path.line_to(at(14., 12.));
                        path.line_to(at(12.7, 13.3));
                        path.line_to(at(3.3, 13.3));
                        path.line_to(at(2., 12.));
                        path.line_to(at(2., 4.));
                        path.close();
                        path.move_to(at(6.7, 2.7));
                        path.line_to(at(6.7, 13.3));
                        for y in [5.3, 8.] {
                            path.move_to(at(4., y));
                            path.line_to(at(4.7, y));
                        }
                    }
                    Self::Note => {
                        path.move_to(at(3.5, 1.5));
                        path.line_to(at(9.5, 1.5));
                        path.line_to(at(12.5, 4.5));
                        path.line_to(at(12.5, 14.5));
                        path.line_to(at(3.5, 14.5));
                        path.close();
                        path.move_to(at(9.5, 1.5));
                        path.line_to(at(9.5, 4.5));
                        path.line_to(at(12.5, 4.5));
                        for y in [7.5, 10.5] {
                            path.move_to(at(5.5, y));
                            path.line_to(at(10.5, y));
                        }
                    }
                    Self::Table => {
                        path.move_to(at(1.5, 3.));
                        path.line_to(at(14.5, 3.));
                        path.line_to(at(14.5, 13.));
                        path.line_to(at(1.5, 13.));
                        path.close();
                        path.move_to(at(6., 3.));
                        path.line_to(at(6., 13.));
                        path.move_to(at(1.5, 7.));
                        path.line_to(at(14.5, 7.));
                    }
                    Self::Leave => {
                        path.move_to(at(14., 4.));
                        path.line_to(at(5., 4.));
                        path.line_to(at(5., 20.));
                        path.line_to(at(14., 20.));
                        path.move_to(at(11., 12.));
                        path.line_to(at(21., 12.));
                        path.move_to(at(17., 8.));
                        path.line_to(at(21., 12.));
                        path.line_to(at(17., 16.));
                    }
                    Self::Trash => {
                        path.move_to(at(2., 4.));
                        path.line_to(at(14., 4.));
                        path.move_to(at(6., 4.));
                        path.line_to(at(6., 2.));
                        path.line_to(at(10., 2.));
                        path.line_to(at(10., 4.));
                        path.move_to(at(3.5, 4.));
                        path.line_to(at(4.5, 14.));
                        path.line_to(at(11.5, 14.));
                        path.line_to(at(12.5, 4.));
                        for x in [6.5, 9.5] {
                            path.move_to(at(x, 6.5));
                            path.line_to(at(x, 11.5));
                        }
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, window.text_style().color);
                }
            },
        )
        .size(px(self.size()))
        .flex_none()
    }
}

#[test]
fn document_marks_match_the_fixtures_and_close_retains_a_ten_pixel_glyph() {
    assert_eq!(Glyph::document(DocumentId::HarborNotes), Glyph::Note);
    assert_eq!(Glyph::document(DocumentId::TideLog), Glyph::Table);
    assert_eq!(Glyph::document(DocumentId::Inventory), Glyph::Table);
    assert_eq!(Glyph::Close.size(), 10.);
}
