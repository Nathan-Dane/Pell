use super::{Color, ColorScheme, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HighlightTone {
    Warm,
    Cool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightRecipe {
    pub foreground: Color,
    pub background: Color,
}

impl Theme {
    pub fn highlight(self, tone: HighlightTone) -> HighlightRecipe {
        use ColorScheme::{Dark, Light};
        use HighlightTone::{Cool, Warm};

        let (foreground, background) = match (self.scheme, tone) {
            (Light, Warm) => (0x63370a, 0xffdda8),
            (Light, Cool) => (0x203e80, 0xc9dcff),
            (Dark, Warm) => (0xffe6bb, 0x67451d),
            (Dark, Cool) => (0xe3efff, 0x294f8a),
        };
        HighlightRecipe {
            foreground: Color::opaque(foreground),
            background: Color::opaque(background),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::contrast;

    #[test]
    fn warm_and_cool_highlight_text_has_contrast_in_both_schemes() {
        for scheme in [ColorScheme::Light, ColorScheme::Dark] {
            let theme = Theme {
                scheme,
                ..Default::default()
            };
            let warm = theme.highlight(HighlightTone::Warm);
            let cool = theme.highlight(HighlightTone::Cool);
            assert_ne!(warm.background, cool.background);
            for recipe in [warm, cool] {
                assert_eq!(recipe.foreground.alpha, 1.);
                assert_eq!(recipe.background.alpha, 1.);
                contrast(recipe.foreground.rgb, recipe.background.rgb, 4.5);
            }
        }
    }
}
