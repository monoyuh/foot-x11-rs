//! Software renderer: glyph compositing into an X11 image buffer.

use x11rb::connection::RequestConnection;
use x11rb::protocol::xproto;

use crate::config::Config;
use crate::render::font::{Fonts, Glyph};
use crate::terminal::terminal::{Image, Terminal};
use crate::types::{CellKind, Color, Rgb, Underline};

pub struct VisualInfo {
    pub depth: u8,
    pub red_mask: u32,
    pub green_mask: u32,
    pub blue_mask: u32,
    pub byte_order: u8,
}

pub struct Surface {
    pub width: usize,
    pub height: usize,
    depth: u8,
    masks: (u32, u32, u32),
    byte_order: u8,
    pixels: Vec<u32>,
}

fn shift(mask: u32) -> u32 {
    mask.trailing_zeros()
}

impl Surface {
    pub fn new(width: usize, height: usize, visual: &VisualInfo) -> Self {
        Self {
            width,
            height,
            depth: visual.depth,
            masks: (visual.red_mask, visual.green_mask, visual.blue_mask),
            byte_order: visual.byte_order,
            pixels: vec![0; width * height],
        }
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        if width != self.width || height != self.height {
            self.width = width;
            self.height = height;
            self.pixels = vec![0; width * height];
        }
    }

    fn pack(&self, c: Rgb) -> u32 {
        let (r, g, b) = self.masks;
        let rs = shift(r);
        let gs = shift(g);
        let bs = shift(b);
        (((c.r as u32) << rs) & r) | (((c.g as u32) << gs) & g) | (((c.b as u32) << bs) & b)
    }

    pub fn clear(&mut self, c: Rgb) {
        let p = self.pack(c);
        self.pixels.fill(p);
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: Rgb) {
        let p = self.pack(c);
        for yy in y..(y + h).min(self.height) {
            let start = yy * self.width;
            for xx in x..(x + w).min(self.width) {
                self.pixels[start + xx] = p;
            }
        }
    }

    pub fn blend(&mut self, x: usize, y: usize, fg: Rgb, bg: Rgb, alpha: u8) {
        if x >= self.width || y >= self.height || alpha == 0 {
            return;
        }
        let (r, g, b) = (
            (fg.r as u16 * alpha as u16 + bg.r as u16 * (255 - alpha) as u16) / 255,
            (fg.g as u16 * alpha as u16 + bg.g as u16 * (255 - alpha) as u16) / 255,
            (fg.b as u16 * alpha as u16 + bg.b as u16 * (255 - alpha) as u16) / 255,
        );
        self.pixels[y * self.width + x] = self.pack(Rgb::new(r as u8, g as u8, b as u8));
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        if self.byte_order == 1 {
            for &p in &self.pixels {
                out.extend_from_slice(&p.to_be_bytes());
            }
        } else {
            for &p in &self.pixels {
                out.extend_from_slice(&p.to_ne_bytes());
            }
        }
        out
    }

    pub fn depth(&self) -> u8 {
        self.depth
    }
}

pub struct Renderer {
    pub fonts: Fonts,
    pub surface: Surface,
    pub cell_width: usize,
    pub cell_height: usize,
    bg: Rgb,
    fg: Rgb,
    opacity: f32,
    cursor_style: String,
    blink_on: bool,
}

impl Renderer {
    pub fn new(cfg: &Config, visual: &VisualInfo, width: usize, height: usize) -> anyhow::Result<Self> {
        let fonts = Fonts::new(&cfg.font_family, cfg.font_size, cfg.dpi)?;
        let cell_width = fonts.cell_width;
        let cell_height = fonts.cell_height;
        let bg = cfg.bg();
        let fg = cfg.fg();
        Ok(Self {
            fonts,
            surface: Surface::new(width, height, visual),
            cell_width,
            cell_height,
            bg,
            fg,
            opacity: cfg.opacity,
            cursor_style: cfg.cursor_style.clone(),
            blink_on: true,
        })
    }

    pub fn resize(&mut self, width: usize, height: usize) {
        self.surface.resize(width, height);
    }

    pub fn toggle_blink(&mut self) {
        self.blink_on = !self.blink_on;
    }

    fn draw_glyph(&mut self, gx: usize, gy: usize, glyph: &Glyph, fg: Rgb, bg: Rgb, max_w: usize) {
        let x0 = (gx as i32 + glyph.bearing_x).max(0) as usize;
        let y0 = (gy as i32 - glyph.bearing_y).max(0) as usize;
        let limit_x = (gx + max_w).min(self.surface.width);
        for row in 0..glyph.height {
            let y = y0 + row;
            if y >= self.surface.height {
                break;
            }
            for col in 0..glyph.width {
                let x = x0 + col;
                if x >= limit_x {
                    break;
                }
                let idx = row * glyph.width + col;
                let coverage = *glyph.bitmap.get(idx).unwrap_or(&0);
                if coverage != 0 {
                    self.surface.blend(x, y, fg, bg, coverage);
                }
            }
        }
    }

    pub fn draw<C: RequestConnection>(
        &mut self,
        conn: &C,
        window: u32,
        gc: u32,
        term: &mut Terminal,
    ) -> Result<(), x11rb::errors::ReplyError> {
        let cw = self.cell_width.max(1);
        let ch = self.cell_height.max(1);
        let bg = if self.opacity < 1.0 {
            blend_with_root(self.bg, self.opacity)
        } else {
            self.bg
        };
        self.surface.clear(bg);

        self.draw_images(term);

        let baseline = self.fonts.ascent;
        let selection = term.selection;

        for y in 0..term.rows {
            let line = term.grid.displayed_line(y).to_vec();
            let grid_row = grid_row_for(term, y);
            let screen_y = y * ch;
            for x in 0..term.cols {
                let cell = line[x];
                let (fg, cell_bg) = term.cell_colors(&cell);
                let mut effective_bg = cell_bg;
                if cell_bg == self.bg && self.opacity < 1.0 {
                    effective_bg = bg;
                }

                if selection.active && selection_contains(&selection, grid_row, x, term) {
                    effective_bg = Rgb::new(fg.r, fg.g, fg.b);
                }
                if term
                    .search_matches
                    .iter()
                    .any(|(r, c)| *r == grid_row && x >= *c && x < *c + term.search_term.as_ref().map_or(0, |s| s.len()))
                {
                    effective_bg = Rgb::new(0x55, 0x44, 0x00);
                }

                if effective_bg != bg {
                    self.surface.fill_rect(x * cw, screen_y, cw, ch, effective_bg);
                }

                let screen_x = x * cw;
                match cell.kind {
                    CellKind::Continuation => {}
                    CellKind::Char(c) | CellKind::Wide(c) => {
                        let glyph_col = if cell.attrs.inverse { effective_bg } else { fg };
                        let glyph_bg = if cell.attrs.inverse { fg } else { effective_bg };
                        let glyph = self.fonts.glyph(c, cell.attrs.bold, cell.attrs.italic);
                        let g = Glyph {
                            width: glyph.width,
                            height: glyph.height,
                            bearing_x: glyph.bearing_x,
                            bearing_y: glyph.bearing_y,
                            advance: if matches!(cell.kind, CellKind::Wide(_)) {
                                glyph.advance * 2.0
                            } else {
                                glyph.advance
                            },
                            bitmap: glyph.bitmap.clone(),
                        };
                        self.draw_glyph(
                            screen_x,
                            screen_y + (baseline - 2).max(0) as usize,
                            &g,
                            glyph_col,
                            glyph_bg,
                            cw * if matches!(cell.kind, CellKind::Wide(_)) { 2 } else { 1 },
                        );
                    }
                }

                let underline = cell.attrs.underline;
                if underline != Underline::None || cell.attrs.strikethrough || cell.attrs.hyperlink.is_some() {
                    let color = if underline != Underline::None { fg } else { effective_bg };
                    let uy = match underline {
                        Underline::Double => screen_y + ch - 2,
                        _ => screen_y + ch - 1,
                    };
                    if underline != Underline::None || cell.attrs.hyperlink.is_some() {
                        self.surface.fill_rect(screen_x, uy, cw, 1, color);
                    }
                    if underline == Underline::Double {
                        self.surface.fill_rect(screen_x, uy - 2, cw, 1, color);
                    }
                    if cell.attrs.strikethrough {
                        self.surface.fill_rect(screen_x, screen_y + ch / 2, cw, 1, fg);
                    }
                }
            }
        }

        self.draw_cursor(term);
        term.dirty = false;

        let data = self.surface.bytes();
        xproto::put_image(
            conn,
            xproto::ImageFormat::Z_PIXMAP,
            window,
            gc,
            self.surface.width as u16,
            self.surface.height as u16,
            0,
            0,
            0,
            self.surface.depth(),
            &data,
        )?
        .check()?;
        Ok(())
    }

    fn draw_images(&mut self, term: &Terminal) {
        let cw = self.cell_width as f32;
        let ch = self.cell_height as f32;
        for img in &term.images {
            let ox = img.x as f32 * cw;
            let oy = img.y as f32 * ch;
            for py in 0..img.height {
                let y = oy as usize + py;
                if y >= self.surface.height {
                    break;
                }
                for px in 0..img.width {
                    let x = ox as usize + px;
                    if x >= self.surface.width {
                        break;
                    }
                    let p = img.pixels[py * img.width + px];
                    let a = ((p >> 24) & 0xff) as u8;
                    let r = ((p >> 16) & 0xff) as u8;
                    let g = ((p >> 8) & 0xff) as u8;
                    let b = (p & 0xff) as u8;
                    if a != 0 {
                        let base = self.surface.pixels[y * self.surface.width + x];
                        let (m_r, m_g, m_b) = self.surface.masks;
                        let br = ((base & m_r) >> shift(m_r)) as u8;
                        let bg = ((base & m_g) >> shift(m_g)) as u8;
                        let bb = ((base & m_b) >> shift(m_b)) as u8;
                        self.surface.blend(x, y, Rgb::new(r, g, b), Rgb::new(br, bg, bb), a);
                    }
                }
            }
        }
        let _ = (cw, ch);
    }

    fn draw_cursor(&mut self, term: &Terminal) {
        if !term.cursor_visible || term.grid.view_offset != 0 {
            return;
        }
        let cw = self.cell_width;
        let ch = self.cell_height;
        let x = term.cursor_x * cw;
        let y = term.cursor_y * ch;
        if x + cw > self.surface.width || y + ch > self.surface.height {
            return;
        }
        let color = Rgb::new(0xd0, 0xcf, 0xce);
        let style = if term.cursor_style.is_empty() {
            self.cursor_style.as_str()
        } else {
            term.cursor_style.as_str()
        };
        match style {
            "underline" => self.surface.fill_rect(x, y + ch - 2, cw, 2, color),
            "bar" => self.surface.fill_rect(x, y, 2, ch, color),
            _ => {
                if self.blink_on {
                    self.surface.fill_rect(x, y, cw, ch, color);
                }
            }
        }
    }
}

fn grid_row_for(term: &Terminal, screen_y: usize) -> usize {
    let offset = term.grid.view_offset;
    if offset == 0 {
        screen_y
    } else {
        term.grid.scrollback.len() - offset + screen_y
    }
}

fn selection_contains(sel: &crate::terminal::selection::Selection, row: usize, col: usize, term: &Terminal) -> bool {
    let (a, b) = sel.ordered();
    if !sel.active {
        return false;
    }
    let sb = term.grid.scrollback.len();
    let screen_start = sb.saturating_sub(term.grid.view_offset);
    let screen_row = screen_start + row;
    if screen_row < sb {
        // scrollback rows are addressed directly
        row >= a.row && row <= b.row
    } else {
        let _ = screen_row;
        (screen_row >= a.row && screen_row <= b.row)
            && (col >= a.col.min(term.cols) && col <= b.col.max(0))
    }
}

fn blend_with_root(bg: Rgb, opacity: f32) -> Rgb {
    let root = Rgb::new(0x11, 0x11, 0x11);
    let o = opacity.clamp(0.0, 1.0);
    Rgb::new(
        (bg.r as f32 * o + root.r as f32 * (1.0 - o)) as u8,
        (bg.g as f32 * o + root.g as f32 * (1.0 - o)) as u8,
        (bg.b as f32 * o + root.b as f32 * (1.0 - o)) as u8,
    )
}

#[allow(dead_code)]
fn _unused_color(c: Color) -> Rgb {
    match c {
        Color::Default => Rgb::default(),
        Color::Indexed(i) => crate::types::color256(i),
        Color::Rgb(r) => r,
    }
}

