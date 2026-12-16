//! Semantic sRGB tokens shared by the sample surfaces.
#[derive(Clone, Copy)]
pub struct Palette {
    pub paper: u32,
    pub card: u32,
    pub ink: u32,
    pub quiet: u32,
    pub line: u32,
    pub accent: u32,
    pub on_accent: u32,
    pub hover: u32,
}
pub const LIGHT: Palette = Palette {
    paper: 0xf6f5f0,
    card: 0xffffff,
    ink: 0x202723,
    quiet: 0x59645f,
    line: 0xdedfd9,
    accent: 0x23634f,
    on_accent: 0xffffff,
    hover: 0xe4eee7,
};
pub const DARK: Palette = Palette {
    paper: 0x171c1b,
    card: 0x222927,
    ink: 0xf5f4ed,
    quiet: 0xb5c2bb,
    line: 0x414b46,
    accent: 0x9fdcc1,
    on_accent: 0x14271c,
    hover: 0x32433c,
};
