//! Shared types used across the terminal, renderer and input layers.

/// An RGB colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }
}

/// A terminal colour: either a theme colour, a palette index or a truecolour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Default,
    Indexed(u8),
    Rgb(Rgb),
}

impl Default for Color {
    fn default() -> Self {
        Color::Default
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
}

/// SGR attributes attached to a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attrs {
    pub fg: Color,
    pub bg: Color,
    pub bold: bool,
    pub italic: bool,
    pub underline: Underline,
    pub strikethrough: bool,
    pub inverse: bool,
    pub blink: bool,
    pub hidden: bool,
    pub hyperlink: Option<u16>,
}

impl Default for Attrs {
    fn default() -> Self {
        Self {
            fg: Color::Default,
            bg: Color::Default,
            bold: false,
            italic: false,
            underline: Underline::None,
            strikethrough: false,
            inverse: false,
            blink: false,
            hidden: false,
            hyperlink: None,
        }
    }
}

/// A single grid cell. Wide glyphs occupy the first cell with `wide = true`
/// and a continuation cell carrying `Cpd::Cont`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    Char(char),
    Wide(char),
    Continuation,
}

impl Default for CellKind {
    fn default() -> Self {
        CellKind::Char(' ')
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub kind: CellKind,
    pub attrs: Attrs,
}

impl Cell {
    pub fn is_blank(&self) -> bool {
        match self.kind {
            CellKind::Char(' ') | CellKind::Continuation => true,
            _ => false,
        }
    }

    pub fn text_width(&self) -> usize {
        match self.kind {
            CellKind::Wide(_) => 2,
            CellKind::Continuation => 0,
            _ => 1,
        }
    }
}

/// The 16 ANSI colours plus the 216-colour cube and grey ramp are defined
/// here; applications overriding them via OSC 4 simply replace entries.
pub const ANSI_COLORS: [Rgb; 16] = [
    Rgb::new(0x12, 0x12, 0x12), // 0 black
    Rgb::new(0xd7, 0x3f, 0x4a), // 1 red
    Rgb::new(0x62, 0xb5, 0x4e), // 2 green
    Rgb::new(0xd7, 0xb8, 0x4a), // 3 yellow
    Rgb::new(0x45, 0x89, 0xd4), // 4 blue
    Rgb::new(0xb8, 0x6c, 0xd2), // 5 magenta
    Rgb::new(0x2a, 0xc1, 0xc1), // 6 cyan
    Rgb::new(0xd0, 0xcf, 0xce), // 7 white
    Rgb::new(0x64, 0x64, 0x64), // 8 bright black
    Rgb::new(0xff, 0x61, 0x61), // 9 bright red
    Rgb::new(0x83, 0xd9, 0x74), // 10 bright green
    Rgb::new(0xff, 0xe7, 0x66), // 11 bright yellow
    Rgb::new(0x6a, 0xa9, 0xf7), // 12 bright blue
    Rgb::new(0xd6, 0x8a, 0xea), // 13 bright magenta
    Rgb::new(0x7b, 0xf0, 0xf0), // 14 bright cyan
    Rgb::new(0xff, 0xff, 0xff), // 15 bright white
];

/// Resolve an indexed colour (0..=255) to RGB using the standard xterm cube.
pub fn color256(index: u8) -> Rgb {
    if index < 16 {
        return ANSI_COLORS[index as usize];
    }
    if index < 232 {
        let i = index as u32 - 16;
        let r = i / 36;
        let g = (i % 36) / 6;
        let b = i % 6;
        let level = |v: u32| if v == 0 { 0 } else { 55 + 40 * v } as u8;
        return Rgb::new(level(r), level(g), level(b));
    }
    let v = (index as u32 - 232) * 10 + 8;
    Rgb::new(v as u8, v as u8, v as u8)
}
