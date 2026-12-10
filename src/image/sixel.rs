//! Sixel decoder. Produces a raster overlay placed at the cursor position.

use crate::terminal::terminal::Image;
use crate::types::color256;

pub struct SixelState {
    pub active: bool,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    origin_x: usize,
    origin_y: usize,
    color: u32,
    repeat: usize,
    pixels: Vec<u32>,
    param_kind: Option<u8>,
    param_buf: String,
    had_data: bool,
}

impl SixelState {
    pub fn new() -> Self {
        Self {
            active: false,
            width: 640,
            height: 480,
            x: 0,
            y: 0,
            origin_x: 0,
            origin_y: 0,
            color: 0xffff_ffff,
            repeat: 1,
            pixels: Vec::new(),
            param_kind: None,
            param_buf: String::new(),
            had_data: false,
        }
    }

    pub fn hook(&mut self, params: &[u16], x: usize, y: usize) {
        *self = Self::new();
        self.active = true;
        self.origin_x = x;
        self.origin_y = y;
        if params.len() > 2 && params[2] > 0 {
            self.width = params[2] as usize;
        }
        if params.len() > 3 && params[3] > 0 {
            self.height = params[3] as usize;
        }
        self.pixels = vec![0; self.width * self.height];
    }

    fn select_color(&mut self, idx: usize) {
        let c = color256(idx as u8);
        self.color = 0xff00_0000 | ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
    }

    fn put_pixel(&mut self, x: usize, y: usize) {
        if x < self.width && y < self.height {
            self.pixels[y * self.width + x] = self.color;
            self.had_data = true;
        }
    }

    pub fn put(&mut self, data: &[u8]) {
        let mut i = 0;
        while i < data.len() {
            let b = data[i];
            if let Some(kind) = self.param_kind {
                if b.is_ascii_digit() {
                    self.param_buf.push(b as char);
                    i += 1;
                    continue;
                }
                self.finish_param(kind);
                continue;
            }
            match b {
                b'!' => {
                    self.param_kind = Some(b'!');
                    self.param_buf.clear();
                }
                b'#' => {
                    self.param_kind = Some(b'#');
                    self.param_buf.clear();
                }
                b'$' => {
                    self.param_kind = Some(b'$');
                    self.param_buf.clear();
                }
                b'"' => {
                    self.param_kind = Some(b'"');
                    self.param_buf.clear();
                }
                b'-' => {
                    self.x = 0;
                    self.repeat = 1;
                }
                b'\n' | b'\r' => {
                    self.y += 6;
                    self.x = 0;
                    self.repeat = 1;
                }
                0x3f..=0x7e => {
                    let sixel = b - 0x3f;
                    let rep = self.repeat.max(1);
                    for r in 0..rep {
                        for bit in 0..6 {
                            if sixel & (1 << bit) != 0 {
                                self.put_pixel(self.x + r, self.y + bit);
                            }
                        }
                    }
                    self.x += rep;
                    self.repeat = 1;
                }
                _ => {}
            }
            i += 1;
        }
    }

    fn finish_param(&mut self, kind: u8) {
        let value: usize = self.param_buf.parse().unwrap_or(1);
        match kind {
            b'!' => self.repeat = value.max(1),
            b'#' => self.select_color(value),
            b'$' => {
                let digits: Vec<u8> = self
                    .param_buf
                    .bytes()
                    .filter(|b| b.is_ascii_digit())
                    .map(|b| b - b'0')
                    .collect();
                if digits.len() >= 10 {
                    let w = (digits[6] * 10 + digits[7]) as usize;
                    let h = (digits[8] * 10 + digits[9]) as usize;
                    if w > 0 && h > 0 && w * h <= 64 * 1024 * 1024 {
                        self.width = w;
                        self.height = h;
                        self.pixels = vec![0; w * h];
                    }
                }
            }
            _ => {}
        }
        self.param_kind = None;
        self.param_buf.clear();
    }

    pub fn unhook(&mut self) -> Option<Image> {
        self.active = false;
        if !self.had_data {
            return None;
        }
        Some(Image {
            x: self.origin_x,
            y: self.origin_y,
            width: self.width,
            height: self.height,
            pixels: std::mem::take(&mut self.pixels),
            id: 0,
        })
    }
}
