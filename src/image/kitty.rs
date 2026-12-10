//! Kitty graphics protocol (subset): direct base64 RGB/RGBA/PNG transmission
//! with placement at the cursor.

use std::collections::HashMap;
use std::io::Cursor;

use base64::Engine;

use crate::terminal::terminal::Image;

pub struct KittyState {
    pub active: bool,
    payload: Vec<u8>,
    cell_width: usize,
    cell_height: usize,
}

impl KittyState {
    pub fn new() -> Self {
        Self {
            active: false,
            payload: Vec::new(),
            cell_width: 8,
            cell_height: 16,
        }
    }

    pub fn set_cell_size(&mut self, w: usize, h: usize) {
        self.cell_width = w.max(1);
        self.cell_height = h.max(1);
    }

    pub fn hook(&mut self, _params: &[u16]) {
        self.active = true;
        self.payload.clear();
    }

    pub fn put(&mut self, data: &[u8]) {
        self.payload.extend_from_slice(data);
    }

    pub fn unhook(&mut self, x: usize, y: usize) -> Option<Image> {
        self.active = false;
        let data = std::mem::take(&mut self.payload);
        self.decode(&data, x, y)
    }

    pub fn handle_apc(&mut self, data: &[u8], x: usize, y: usize) -> Option<Image> {
        self.decode(data, x, y)
    }

    fn decode(&self, data: &[u8], x: usize, y: usize) -> Option<Image> {
        let text = String::from_utf8_lossy(data);
        let (control, payload) = match text.find(';') {
            Some(i) => (&text[..i], &text[i + 1..]),
            None => (text.as_ref(), ""),
        };

        let mut opts: HashMap<&str, &str> = HashMap::new();
        for pair in control.split(',') {
            if let Some((k, v)) = pair.split_once('=') {
                opts.insert(k.trim(), v.trim());
            }
        }

        let action: u32 = opts.get("a").and_then(|v| v.parse().ok()).unwrap_or(0);
        if action != 0 && action != 1 && action != 2 {
            return None;
        }

        let clean: String = payload
            .bytes()
            .filter(|b| !b.is_ascii_whitespace() && *b != 0x1b)
            .map(|b| b as char)
            .collect();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(clean.as_bytes())
            .ok()?;

        let format: u32 = opts.get("f").and_then(|v| v.parse().ok()).unwrap_or(24);
        let pixels = if format == 100 {
            decode_png(&raw)?
        } else {
            let bpp = if format == 32 { 4 } else { 3 };
            if bpp == 4 {
                raw.chunks_exact(4)
                    .map(|c| {
                        u32::from_be_bytes([255, c[0], c[1], c[2]])
                    })
                    .collect()
            } else {
                raw.chunks_exact(3)
                    .map(|c| u32::from_be_bytes([255, c[0], c[1], c[2]]))
                    .collect()
            }
        };

        let px_w: usize = opts.get("s").and_then(|v| v.parse().ok()).unwrap_or(0);
        let px_h: usize = opts.get("v").and_then(|v| v.parse().ok()).unwrap_or(0);
        let cols: usize = opts.get("c").and_then(|v| v.parse().ok()).unwrap_or(0);
        let rows: usize = opts.get("r").and_then(|v| v.parse().ok()).unwrap_or(0);
        let width = if px_w > 0 {
            px_w
        } else if cols > 0 {
            cols * self.cell_width
        } else {
            (pixels.len() as f64).sqrt() as usize
        };
        let height = if px_h > 0 {
            px_h
        } else if rows > 0 {
            rows * self.cell_height
        } else if width > 0 {
            pixels.len() / width
        } else {
            0
        };
        if width == 0 || height == 0 || pixels.len() < width * height {
            return None;
        }

        Some(Image {
            x,
            y,
            width,
            height,
            pixels: pixels[..width * height].to_vec(),
            id: opts.get("i").and_then(|v| v.parse().ok()).unwrap_or(0),
        })
    }
}

fn decode_png(raw: &[u8]) -> Option<Vec<u32>> {
    let mut decoder = png::Decoder::new(Cursor::new(raw));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16,
    );
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let mut out = Vec::with_capacity(info.width as usize * info.height as usize);
    match info.color_type {
        png::ColorType::Rgba => {
            for c in bytes.chunks_exact(4) {
                out.push(u32::from_be_bytes([c[3], c[0], c[1], c[2]]));
            }
        }
        png::ColorType::Rgb => {
            for c in bytes.chunks_exact(3) {
                out.push(u32::from_be_bytes([255, c[0], c[1], c[2]]));
            }
        }
        _ => return None,
    }
    Some(out)
}
