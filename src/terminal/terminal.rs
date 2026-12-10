//! Terminal emulation core: grid state, modes and escape-sequence handling.

use std::collections::HashMap;

use unicode_width::UnicodeWidthChar;

use crate::config::Config;
use crate::terminal::grid::Grid;
use crate::terminal::parser::Processor;
use crate::terminal::selection::Selection;
use crate::types::{color256, Attrs, Cell, CellKind, Color, Rgb, Underline};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseMode {
    Off,
    X10,
    Normal,
    Button,
    Any,
    SgrNormal,
    SgrButton,
    SgrAny,
}

impl MouseMode {
    pub fn enabled(&self) -> bool {
        *self != MouseMode::Off
    }
    pub fn sgr(&self) -> bool {
        matches!(self, Self::SgrNormal | Self::SgrButton | Self::SgrAny)
    }
}

/// A rendered image overlay (sixel or kitty protocol).
#[derive(Clone, Debug)]
pub struct Image {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
    pub id: u32,
}

pub struct Terminal {
    pub grid: Grid,
    pub cols: usize,
    pub rows: usize,
    pub cursor_x: usize,
    pub cursor_y: usize,
    pub saved: Option<(usize, usize, Attrs, bool, bool)>,
    pub attrs: Attrs,
    pub default_attrs: Attrs,
    pub pending_wrap: bool,
    pub last_char: Option<char>,
    pub fg: Rgb,
    pub bg: Rgb,
    pub palette: [Rgb; 16],
    pub title: String,
    pub icon_title: String,
    pub selection: Selection,
    pub dirty: bool,
    pub bell: bool,
    pub clipboard: Option<String>,
    pub hyperlinks: HashMap<u16, (String, String)>,
    pub next_hyperlink: u16,
    pub images: Vec<Image>,
    pub cursor_style: String,

    pub top_margin: usize,
    pub bottom_margin: usize,
    pub origin_mode: bool,
    pub auto_wrap: bool,
    pub insert_mode: bool,
    pub cursor_visible: bool,
    pub reverse_video: bool,
    pub application_cursor_keys: bool,
    pub application_keypad: bool,
    pub mouse_mode: MouseMode,
    pub bracketed_paste: bool,
    pub focus_tracking: bool,
    pub alt_screen: bool,
    pub normal_screen: Option<(Grid, usize, usize)>,
    pub tab_stops: Vec<usize>,
    pub search_term: Option<String>,
    pub search_matches: Vec<(usize, usize)>,

    pub sixel: crate::image::sixel::SixelState,
    pub kitty: crate::image::kitty::KittyState,
    parser: crate::terminal::parser::Parser,
    device_response: Option<Vec<u8>>,
}

impl Terminal {
    pub fn new(cols: usize, rows: usize, cfg: &Config) -> Self {
        let fg = cfg.fg();
        let bg = cfg.bg();
        let palette = cfg.palette();
        let default_attrs = Attrs {
            fg: Color::Default,
            bg: Color::Default,
            ..Attrs::default()
        };
        let tab_stops = (0..cols).step_by(8).collect();
        Self {
            grid: Grid::new(cols, rows, cfg.scrollback),
            cols,
            rows,
            cursor_x: 0,
            cursor_y: 0,
            saved: None,
            attrs: default_attrs,
            default_attrs,
            pending_wrap: false,
            last_char: None,
            fg,
            bg,
            palette,
            title: cfg.title.clone(),
            icon_title: String::new(),
            selection: Selection::default(),
            dirty: true,
            bell: false,
            clipboard: None,
            hyperlinks: HashMap::new(),
            next_hyperlink: 1,
            images: Vec::new(),
            cursor_style: cfg.cursor_style.clone(),
            top_margin: 0,
            bottom_margin: rows.saturating_sub(1),
            origin_mode: false,
            auto_wrap: true,
            insert_mode: false,
            cursor_visible: true,
            reverse_video: false,
            application_cursor_keys: false,
            application_keypad: false,
            mouse_mode: MouseMode::Off,
            bracketed_paste: false,
            focus_tracking: false,
            alt_screen: false,
            normal_screen: None,
            tab_stops,
            search_term: None,
            search_matches: Vec::new(),
            sixel: crate::image::sixel::SixelState::new(),
            kitty: crate::image::kitty::KittyState::new(),
            parser: crate::terminal::parser::Parser::new(),
            device_response: None,
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.grid.resize(cols, rows);
        self.bottom_margin = rows.saturating_sub(1);
        self.top_margin = 0;
        self.cursor_x = self.cursor_x.min(cols.saturating_sub(1));
        self.cursor_y = self.cursor_y.min(rows.saturating_sub(1));
        self.tab_stops = (0..cols).step_by(8).collect();
        self.selection.clear();
        self.pending_wrap = false;
        self.dirty = true;
    }

    pub fn feed(&mut self, data: &[u8]) {
        let mut parser = std::mem::take(&mut self.parser);
        parser.feed(data, self);
        self.parser = parser;
    }

    pub fn parser(&self) -> &crate::terminal::parser::Parser {
        &self.parser
    }

    fn clamp_cursor(&mut self) {
        self.cursor_x = self.cursor_x.min(self.cols.saturating_sub(1));
        self.cursor_y = self.cursor_y.clamp(self.top_margin, self.bottom_margin.max(self.top_margin));
    }

    fn write_cell(&mut self, x: usize, y: usize, cell: Cell) {
        if x < self.cols && y < self.rows {
            self.grid.row_mut(y)[x] = cell;
        }
    }

    fn index(&mut self) {
        if self.cursor_y == self.bottom_margin {
            self.grid.scroll_up(self.top_margin, self.bottom_margin, 1);
        } else if self.cursor_y < self.rows.saturating_sub(1) {
            self.cursor_y += 1;
        }
        self.dirty = true;
    }

    fn reverse_index(&mut self) {
        if self.cursor_y == self.top_margin {
            self.grid.scroll_down(self.top_margin, self.bottom_margin, 1);
        } else if self.cursor_y > 0 {
            self.cursor_y -= 1;
        }
        self.dirty = true;
    }

    fn effective_cursor_y(&self) -> usize {
        if self.origin_mode {
            self.top_margin + self.cursor_y
        } else {
            self.cursor_y
        }
    }

    fn put_char(&mut self, c: char) {
        if self.pending_wrap && self.auto_wrap {
            self.carriage_return();
            self.linefeed();
            self.pending_wrap = false;
        }

        let width = UnicodeWidthChar::width(c).unwrap_or(1);
        if width == 0 {
            return;
        }

        let y = self.effective_cursor_y();
        if width >= 2 {
            if self.cursor_x + 1 >= self.cols {
                if self.auto_wrap {
                    self.pending_wrap = true;
                }
                return;
            }
            if self.insert_mode {
                self.insert_cells(self.cursor_x, y, 2);
            }
            self.write_cell(self.cursor_x, y, Cell { kind: CellKind::Wide(c), attrs: self.attrs });
            self.write_cell(self.cursor_x + 1, y, Cell { kind: CellKind::Continuation, attrs: self.attrs });
            self.cursor_x += 2;
        } else {
            if self.cursor_x >= self.cols {
                return;
            }
            if self.insert_mode {
                self.insert_cells(self.cursor_x, y, 1);
            }
            self.write_cell(self.cursor_x, y, Cell { kind: CellKind::Char(c), attrs: self.attrs });
            self.cursor_x += 1;
        }

        self.last_char = Some(c);
        if self.cursor_x >= self.cols {
            if self.auto_wrap {
                self.pending_wrap = true;
            } else {
                self.cursor_x = self.cols - 1;
            }
        }
        self.dirty = true;
    }

    fn insert_cells(&mut self, x: usize, y: usize, n: usize) {
        let row = self.grid.row_mut(y);
        let end = row.len().saturating_sub(n);
        if x <= end {
            for i in (x..end).rev() {
                row[i + n] = row[i];
            }
        }
        for i in x..self.cols.min(x + n) {
            row[i] = Cell::default();
        }
    }

    fn carriage_return(&mut self) {
        self.cursor_x = 0;
        self.pending_wrap = false;
    }

    fn linefeed(&mut self) {
        self.index();
        if !self.origin_mode {
            self.cursor_x = self.cursor_x;
        }
        self.pending_wrap = false;
    }

    fn tab(&mut self) {
        let next = self
            .tab_stops
            .iter()
            .find(|&&s| s > self.cursor_x)
            .copied()
            .unwrap_or(self.cols - 1);
        self.cursor_x = next.min(self.cols - 1);
        self.pending_wrap = false;
    }

    fn back_tab(&mut self, n: usize) {
        for _ in 0..n {
            let prev = self.tab_stops.iter().rev().find(|&&s| s < self.cursor_x).copied();
            self.cursor_x = prev.unwrap_or(0);
        }
    }

    fn resolve_color(&self, c: Color, inverse: bool) -> Rgb {
        let c = if inverse {
            match c {
                Color::Default => Color::Rgb(self.bg),
                Color::Indexed(i) => Color::Indexed(i),
                Color::Rgb(r) => Color::Rgb(r),
            }
        } else {
            c
        };
        match c {
            Color::Default => if inverse { self.fg } else { self.bg },
            Color::Indexed(i) => color256(i),
            Color::Rgb(r) => r,
        }
    }

    pub fn cell_colors(&self, cell: &Cell) -> (Rgb, Rgb) {
        if cell.attrs.hidden {
            return (self.bg, self.bg);
        }
        if cell.attrs.inverse ^ self.reverse_video {
            (self.resolve_color(cell.attrs.bg, true), self.resolve_color(cell.attrs.fg, true))
        } else {
            (self.resolve_color(cell.attrs.fg, false), self.resolve_color(cell.attrs.bg, false))
        }
    }

    fn save_cursor(&mut self) {
        self.saved = Some((
            self.cursor_x,
            self.cursor_y,
            self.attrs,
            self.origin_mode,
            self.auto_wrap,
        ));
    }

    fn restore_cursor(&mut self) {
        if let Some((x, y, attrs, origin, wrap)) = self.saved {
            self.cursor_x = x;
            self.cursor_y = y;
            self.attrs = attrs;
            self.origin_mode = origin;
            self.auto_wrap = wrap;
            self.pending_wrap = false;
            self.clamp_cursor();
        }
    }

    fn reset(&mut self) {
        let fg = self.fg;
        let bg = self.bg;
        let palette = self.palette;
        let style = self.cursor_style.clone();
        let limit = self.grid.limit;
        *self = Self::new(self.cols, self.rows, &Config::default());
        self.fg = fg;
        self.bg = bg;
        self.palette = palette;
        self.cursor_style = style;
        self.grid.limit = limit;
        self.dirty = true;
    }

    fn set_mode(&mut self, private: u8, enable: bool, params: &[u16]) {
        for p in params {
            let p = *p as u32;
            if private == b'?' {
                match p {
                    1 => self.application_cursor_keys = enable,
                    3 => {} // 132-column mode, ignored
                    4 => self.insert_mode = enable,
                    6 => self.origin_mode = enable,
                    7 => self.auto_wrap = enable,
                    12 => {} // cursor blink
                    25 => self.cursor_visible = enable,
                    1000 => self.mouse_mode = if enable { MouseMode::Normal } else { MouseMode::Off },
                    1002 => self.mouse_mode = if enable { MouseMode::Button } else { MouseMode::Off },
                    1003 => self.mouse_mode = if enable { MouseMode::Any } else { MouseMode::Off },
                    1004 => self.focus_tracking = enable,
                    1005 => {
                        if enable && matches!(self.mouse_mode, MouseMode::Normal) {
                            self.mouse_mode = MouseMode::SgrNormal
                        }
                    }
                    1006 => {
                        self.mouse_mode = match (enable, self.mouse_mode) {
                            (true, MouseMode::Normal) => MouseMode::SgrNormal,
                            (true, MouseMode::Button) => MouseMode::SgrButton,
                            (true, MouseMode::Any) => MouseMode::SgrAny,
                            (false, MouseMode::SgrNormal) => MouseMode::Normal,
                            (false, MouseMode::SgrButton) => MouseMode::Button,
                            (false, MouseMode::SgrAny) => MouseMode::Any,
                            _ => self.mouse_mode,
                        }
                    }
                    1015 => {
                        if enable {
                            self.mouse_mode = MouseMode::X10
                        }
                    }
                    1034 => {} // 8-bit meta
                    1049 => {
                        if enable {
                            if !self.alt_screen {
                                let limit = self.grid.limit;
                                let saved = std::mem::replace(
                                    &mut self.grid,
                                    Grid::new(self.cols, self.rows, limit),
                                );
                                self.normal_screen = Some((saved, self.cursor_x, self.cursor_y));
                                self.alt_screen = true;
                            }
                            self.cursor_x = 0;
                            self.cursor_y = 0;
                        } else if self.alt_screen {
                            if let Some((grid, x, y)) = self.normal_screen.take() {
                                self.grid = grid;
                                self.cursor_x = x;
                                self.cursor_y = y;
                            }
                            self.alt_screen = false;
                        }
                        self.selection.clear();
                    }
                    2004 => self.bracketed_paste = enable,
                    _ => {}
                }
            } else if private == 0 {
                match p {
                    4 => self.insert_mode = enable,
                    20 => self.auto_wrap = enable,
                    _ => {}
                }
            }
        }
        self.dirty = true;
    }

    fn sgr(&mut self, params: &[u16]) {
        if params.is_empty() {
            self.attrs = self.default_attrs;
            return;
        }
        let mut i = 0;
        while i < params.len() {
            let p = params[i] as u32;
            match p {
                0 => self.attrs = self.default_attrs,
                1 => self.attrs.bold = true,
                2 => self.attrs.bold = false,
                3 => self.attrs.italic = true,
                4 => self.attrs.underline = Underline::Single,
                5 | 6 => self.attrs.blink = true,
                7 => self.attrs.inverse = true,
                8 => self.attrs.hidden = true,
                9 => self.attrs.strikethrough = true,
                21 | 22 => self.attrs.bold = false,
                23 => self.attrs.italic = false,
                24 => self.attrs.underline = Underline::None,
                25 => self.attrs.blink = false,
                27 => self.attrs.inverse = false,
                28 => self.attrs.hidden = false,
                29 => self.attrs.strikethrough = false,
                30..=37 => self.attrs.fg = Color::Indexed((p - 30) as u8),
                38 => {
                    if i + 1 < params.len() {
                        match params[i + 1] {
                            5 if i + 2 < params.len() => {
                                self.attrs.fg = Color::Indexed(params[i + 2] as u8);
                                i += 2;
                            }
                            2 if i + 4 < params.len() => {
                                self.attrs.fg = Color::Rgb(Rgb::new(
                                    params[i + 2] as u8,
                                    params[i + 3] as u8,
                                    params[i + 4] as u8,
                                ));
                                i += 4;
                            }
                            _ => {}
                        }
                    }
                }
                39 => self.attrs.fg = Color::Default,
                40..=47 => self.attrs.bg = Color::Indexed((p - 40) as u8),
                48 => {
                    if i + 1 < params.len() {
                        match params[i + 1] {
                            5 if i + 2 < params.len() => {
                                self.attrs.bg = Color::Indexed(params[i + 2] as u8);
                                i += 2;
                            }
                            2 if i + 4 < params.len() => {
                                self.attrs.bg = Color::Rgb(Rgb::new(
                                    params[i + 2] as u8,
                                    params[i + 3] as u8,
                                    params[i + 4] as u8,
                                ));
                                i += 4;
                            }
                            _ => {}
                        }
                    }
                }
                49 => self.attrs.bg = Color::Default,
                90..=97 => self.attrs.fg = Color::Indexed((p - 90 + 8) as u8),
                100..=107 => self.attrs.bg = Color::Indexed((p - 100 + 8) as u8),
                _ => {}
            }
            i += 1;
        }
    }

    fn osc(&mut self, data: &[u8]) {
        let s = String::from_utf8_lossy(data);
        let mut parts = s.splitn(2, ';');
        let code = parts.next().unwrap_or("");
        let value = parts.next().unwrap_or("");
        match code {
            "0" | "1" | "2" => {
                self.title = value.to_string();
                self.icon_title = value.to_string();
            }
            "4" => {
                let mut kv = value.split(';');
                if let (Some(idx), Some(color)) = (kv.next(), kv.next()) {
                    if let (Ok(i), c) = (idx.parse::<usize>(), crate::config::parse_color(color)) {
                        if i < 16 {
                            self.palette[i] = c;
                        }
                    }
                }
            }
            "8" => {
                let mut kv = value.split(';');
                let uri = kv.next().unwrap_or("").to_string();
                let id = kv.next().unwrap_or("").to_string();
                if uri.is_empty() {
                    self.attrs.hyperlink = None;
                } else {
                    let key = self.next_hyperlink;
                    self.next_hyperlink = self.next_hyperlink.wrapping_add(1);
                    self.hyperlinks.insert(key, (uri, id));
                    self.attrs.hyperlink = Some(key);
                }
            }
            "10" => {
                self.fg = crate::config::parse_color(value);
            }
            "11" => {
                self.bg = crate::config::parse_color(value);
            }
            "52" => {
                self.clipboard = Some(value.to_string());
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn csi(&mut self, private: u8, params: &[u16], _intermediates: &[u8], final_byte: u8) {
        let param = |i: usize, default: u16| -> usize {
            params.get(i).copied().unwrap_or(default) as usize
        };
        let n = param(0, 1).max(1);
        match final_byte {
            b'@' => {
                let y = self.effective_cursor_y();
                self.insert_cells(self.cursor_x, y, n);
            }
            b'A' => self.cursor_y = self.cursor_y.saturating_sub(n).max(self.top_margin),
            b'B' => self.cursor_y = (self.cursor_y + n).min(self.bottom_margin),
            b'C' => self.cursor_x = (self.cursor_x + n).min(self.cols - 1),
            b'D' => self.cursor_x = self.cursor_x.saturating_sub(n),
            b'E' => {
                self.cursor_y = (self.cursor_y + n).min(self.bottom_margin);
                self.cursor_x = 0;
            }
            b'F' => {
                self.cursor_y = self.cursor_y.saturating_sub(n).max(self.top_margin);
                self.cursor_x = 0;
            }
            b'G' | b'`' => self.cursor_x = param(0, 1).saturating_sub(1).min(self.cols - 1),
            b'H' | b'f' => {
                let row = param(0, 1).saturating_sub(1);
                let col = param(1, 1).saturating_sub(1);
                self.cursor_y = if self.origin_mode {
                    self.top_margin + row
                } else {
                    row
                };
                self.cursor_x = col;
                self.pending_wrap = false;
            }
            b'I' => {
                let next = self.tab_stops.iter().find(|&&s| s > self.cursor_x).copied().unwrap_or(self.cols - 1);
                self.cursor_x = next;
            }
            b'J' => {
                let mode = param(0, 0);
                let y = self.effective_cursor_y();
                match mode {
                    0 => {
                        if self.cursor_x < self.cols {
                            self.grid.row_mut(y)[self.cursor_x..].fill(Cell { kind: CellKind::Char(' '), attrs: self.attrs });
                        }
                        for r in y + 1..self.rows {
                            self.grid.row_mut(r).fill(Cell::default());
                        }
                    }
                    1 => {
                        for r in 0..y {
                            self.grid.row_mut(r).fill(Cell::default());
                        }
                        if self.cursor_x + 1 <= self.cols {
                            self.grid.row_mut(y)[..=self.cursor_x.min(self.cols - 1)].fill(Cell::default());
                        }
                    }
                    2 | 3 => {
                        for r in 0..self.rows {
                            self.grid.row_mut(r).fill(Cell::default());
                        }
                        if mode == 3 {
                            self.grid.scrollback.clear();
                            self.grid.view_offset = 0;
                        }
                    }
                    _ => {}
                }
            }
            b'K' => {
                let mode = param(0, 0);
                let y = self.effective_cursor_y();
                let row = self.grid.row_mut(y);
                match mode {
                    0 => {
                        for c in row.iter_mut().skip(self.cursor_x) {
                            *c = Cell { kind: CellKind::Char(' '), attrs: self.attrs };
                        }
                    }
                    1 => {
                        for c in row.iter_mut().take(self.cursor_x + 1) {
                            *c = Cell::default();
                        }
                    }
                    2 => row.fill(Cell::default()),
                    _ => {}
                }
            }
            b'L' => {
                let y = self.effective_cursor_y();
                self.grid.insert_lines(y, self.bottom_margin, n);
            }
            b'M' => {
                let y = self.effective_cursor_y();
                self.grid.delete_lines(y, self.bottom_margin, n);
            }
            b'P' => {
                let y = self.effective_cursor_y();
                let row = self.grid.row_mut(y);
                let x = self.cursor_x;
                let end = row.len().saturating_sub(n);
                if x <= end {
                    for i in x..end {
                        row[i] = row[i + n];
                    }
                }
                for i in end..self.cols {
                    row[i] = Cell::default();
                }
            }
            b'S' => self.grid.scroll_up(self.top_margin, self.bottom_margin, n),
            b'T' => self.grid.scroll_down(self.top_margin, self.bottom_margin, n),
            b'X' => {
                let y = self.effective_cursor_y();
                let row = self.grid.row_mut(y);
                for i in self.cursor_x..self.cols.min(self.cursor_x + n) {
                    row[i] = Cell { kind: CellKind::Char(' '), attrs: self.attrs };
                }
            }
            b'Z' => self.back_tab(n),
            b'b' => {
                let count = param(0, 1);
                let c = self.last_char.unwrap_or(' ');
                for _ in 0..count {
                    self.put_char(c);
                }
            }
            b'c' => {
                // Primary DA: VT220 with sixel + 256 colours.
                // Emitted through the PTY by main via a pending response.
                self.device_response = Some(b"\x1b[?62;1;2;6;7;9;22c".to_vec());
            }
            b'd' => self.cursor_y = param(0, 1).saturating_sub(1).min(self.rows - 1),
            b'e' => self.cursor_y = (self.cursor_y + n).min(self.rows - 1),
            b'g' => {
                let mode = param(0, 0);
                if mode == 3 {
                    self.tab_stops.clear();
                } else if mode == 0 {
                    self.tab_stops.retain(|&t| t != self.cursor_x);
                }
            }
            b'h' => self.set_mode(private, true, params),
            b'l' => self.set_mode(private, false, params),
            b'm' => self.sgr(params),
            b'n' => {
                if param(0, 0) == 5 {
                    self.device_response = Some(b"\x1b[0n".to_vec());
                } else if param(0, 0) == 6 {
                    let y = if self.origin_mode { self.cursor_y + 1 } else { self.cursor_y + 1 };
                    self.device_response = Some(format!("\x1b[{};{}R", y, self.cursor_x + 1).into_bytes());
                }
            }
            b'q' => {
                self.cursor_style = match param(0, 0) {
                    0 | 1 => "block".into(),
                    2 => "underline".into(),
                    3 => "bar".into(),
                    _ => self.cursor_style.clone(),
                };
            }
            b'r' => {
                let top = param(0, 1).saturating_sub(1);
                let bottom = param(1, self.rows as u16).saturating_sub(1);
                self.top_margin = top.min(self.rows - 1);
                self.bottom_margin = bottom.min(self.rows - 1).max(self.top_margin);
                self.cursor_y = self.top_margin;
                self.cursor_x = 0;
            }
            b's' => self.save_cursor(),
            b'u' => self.restore_cursor(),
            b't' => {
                // Window manipulation: report size for 18/19.
                match param(0, 0) {
                    18 => self.device_response = Some(format!("\x1b[8;{};{}t", self.rows, self.cols).into_bytes()),
                    19 => self.device_response = Some(format!("\x1b[9;{};{}t", self.rows, self.cols).into_bytes()),
                    _ => {}
                }
            }
            _ => {}
        }
        self.clamp_cursor();
        self.dirty = true;
    }

    pub fn search(&mut self, term: &str) {
        self.search_term = Some(term.to_string());
        self.search_matches.clear();
        if term.is_empty() {
            return;
        }
        for row in 0..self.grid.total_lines() {
            let line: String = self.grid.line(row).iter().map(|c| match c.kind {
                CellKind::Char(c) | CellKind::Wide(c) => c,
                CellKind::Continuation => ' ',
            }).collect();
            let mut start = 0;
            while let Some(idx) = line[start..].find(term) {
                let col = start + idx;
                self.search_matches.push((row, col));
                start = col + term.len().max(1);
                if start >= line.len() {
                    break;
                }
            }
        }
    }

    pub fn clear_search(&mut self) {
        self.search_term = None;
        self.search_matches.clear();
    }
}

impl Default for Terminal {
    fn default() -> Self {
        Self::new(80, 24, &Config::default())
    }
}

// Fields added via a separate impl block to keep the struct literal tidy.
impl Terminal {
    pub fn take_device_response(&mut self) -> Option<Vec<u8>> {
        self.device_response.take()
    }
}

include!("terminal_extra.rs");
