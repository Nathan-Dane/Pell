use gpui::{Canvas, PathBuilder, canvas, point, prelude::*, px};
use pell_views::presentation::gallery_documents::DocumentId;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Glyph {
    Close,
    Chevron,
    Note,
    Table,
}

pub(super) const DOCUMENT_WIDTH: f32 = 16.;

impl Glyph {
    pub(super) fn document(id: DocumentId) -> Self {
        match id {
            DocumentId::TideLog | DocumentId::Inventory => Self::Table,
            _ => Self::Note,
        }
    }

    fn size(self) -> f32 {
        match self {
            Self::Close | Self::Chevron => 10.,
            Self::Note | Self::Table => DOCUMENT_WIDTH,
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
                    Self::Chevron => {
                        path.move_to(at(2., 4.));
                        path.line_to(at(5., 7.));
                        path.line_to(at(8., 4.));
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
