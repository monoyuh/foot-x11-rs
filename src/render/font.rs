//! Font discovery, rasterisation and glyph caching.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{anyhow, Result};
use freetype::face::LoadFlag;
use freetype::Library;

const STYLE_BITS: u8 = 0b11;

#[derive(Clone, Debug)]
pub struct Glyph {
    pub width: usize,
    pub height: usize,
    pub bearing_x: i32,
    pub bearing_y: i32,
    pub advance: f32,
    pub bitmap: Vec<u8>,
}

pub struct Fonts {
    faces: [freetype::Face; 4],
    pub cell_width: usize,
    pub cell_height: usize,
    pub ascent: i32,
    pub underline_y: i32,
    cache: HashMap<(char, u8), Glyph>,
}

fn find_font(family: &str, style: &str) -> Option<PathBuf> {
    let fc = fontconfig::Fontconfig::new()?;
    fc.find(family, Some(style))
        .map(|f| f.path)
        .or_else(|| fc.find(family, None).map(|f| f.path))
}

fn fallback_path() -> PathBuf {
    for p in [
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation2/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/freefont/FreeMono.ttf",
    ] {
        if std::path::Path::new(p).exists() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf")
}

impl Fonts {
    pub fn new(family: &str, size: u32, dpi: f32) -> Result<Self> {
        let lib = Library::init()?;
        let pixel = (size as f32 * (dpi / 96.0)).round().max(1.0) as u32;

        let styles = ["Regular", "Bold", "Italic", "Bold Italic"];
        let mut faces = Vec::with_capacity(4);
        let default_path = find_font(family, "Regular")
            .or_else(|| find_font("monospace", "Regular"))
            .unwrap_or_else(fallback_path);

        for style in styles {
            let path = find_font(family, style)
                .unwrap_or_else(|| default_path.clone());
            let index = fontconfig::Fontconfig::new()
                .and_then(|fc| fc.find(family, Some(style)))
                .and_then(|f| f.index)
                .unwrap_or(0) as isize;
            let face = lib
                .new_face(&path, index)
                .or_else(|_| lib.new_face(&default_path, 0))?;
            face.set_pixel_sizes(0, pixel)?;
            faces.push(face);
        }

        let faces: [freetype::Face; 4] = faces
            .try_into()
            .map_err(|_| anyhow!("font face setup failed"))?;

        let metrics = faces[0]
            .size_metrics()
            .ok_or_else(|| anyhow!("font has no size metrics"))?;
        let cell_height = ((metrics.height as f64) / 64.0).ceil().max(1.0) as usize;
        let ascent = ((metrics.ascender as f64) / 64.0).round() as i32;
        let underline_y = (ascent as f32 * 0.16).round() as i32;

        let mut cell_width = 1usize;
        for c in ['M', 'W', '0', 'i', '中'] {
            let g = rasterize(&faces[0], c)?;
            cell_width = cell_width.max(g.advance.ceil().max(1.0) as usize);
        }

        let mut fonts = Self {
            faces,
            cell_width,
            cell_height,
            ascent,
            underline_y,
            cache: HashMap::new(),
        };
        for c in [' ', 'M', '0', '中'] {
            for style in 0..4u8 {
                let g = rasterize(&fonts.faces[style as usize], c)?;
                fonts.cache.insert((c, style), g);
            }
        }
        Ok(fonts)
    }

    pub fn glyph(&mut self, c: char, bold: bool, italic: bool) -> &Glyph {
        let style = (if bold { 1 } else { 0 }) | (if italic { 2 } else { 0 });
        let key = (c, style);
        if !self.cache.contains_key(&key) {
            if let Ok(g) = rasterize(&self.faces[style as usize], c) {
                self.cache.insert(key, g);
            } else {
                self.cache.insert(key, Glyph {
                    width: 0,
                    height: 0,
                    bearing_x: 0,
                    bearing_y: 0,
                    advance: self.cell_width as f32,
                    bitmap: Vec::new(),
                });
            }
        }
        self.cache.get(&key).unwrap()
    }
}

fn rasterize(face: &freetype::Face, c: char) -> Result<Glyph> {
    face.load_char(c as usize, LoadFlag::RENDER)?;
    let slot = face.glyph();
    let bitmap = slot.bitmap();
    let rows = bitmap.rows() as usize;
    let width = bitmap.width() as usize;
    let pitch = bitmap.pitch().unsigned_abs() as usize;
    let src = bitmap.buffer();
    let mut bitmap_data = Vec::with_capacity(rows * width);
    for y in 0..rows {
        let start = y * pitch;
        if start + width > src.len() {
            break;
        }
        bitmap_data.extend_from_slice(&src[start..start + width]);
    }
    let metrics = slot.metrics();
    let advance = slot.advance().x as f32 / 64.0;
    Ok(Glyph {
        width,
        height: bitmap_data.len().max(1) / width.max(1),
        bearing_x: (metrics.horiBearingX / 64) as i32,
        bearing_y: (metrics.horiBearingY / 64) as i32,
        advance,
        bitmap: bitmap_data,
    })
}

#[allow(dead_code)]
pub fn style_index(bold: bool, italic: bool) -> u8 {
    ((if bold { 1 } else { 0 }) | (if italic { 2 } else { 0 })) & STYLE_BITS
}
