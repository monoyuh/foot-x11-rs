// Included at the end of terminal.rs: the Processor implementation.

impl Processor for Terminal {
    fn print(&mut self, c: char) {
        self.put_char(c);
    }

    fn execute(&mut self, c: u8) {
        match c {
            0x00 | 0x01 | 0x02 | 0x03 | 0x04 | 0x05 | 0x06 | 0x0e | 0x0f | 0x1a => {}
            0x07 => self.bell = true,
            0x08 => {
                self.cursor_x = self.cursor_x.saturating_sub(1);
                self.pending_wrap = false;
            }
            0x09 => self.tab(),
            0x0a | 0x0b | 0x0c => self.linefeed(),
            0x0d => self.carriage_return(),
            0x18 => self.pending_wrap = false,
            0x1b => {}
            0x7f => {}
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, private: u8, params: &[u16], intermediates: &[u8], final_byte: u8) {
        self.csi(private, params, intermediates, final_byte);
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: u8) {
        match (intermediates, final_byte) {
            (&[], b'7') => self.save_cursor(),
            (&[], b'8') => self.restore_cursor(),
            (&[], b'D') => self.index(),
            (&[], b'E') => {
                self.carriage_return();
                self.index();
            }
            (&[], b'M') => self.reverse_index(),
            (&[], b'c') => self.reset(),
            (&[], b'=') => self.application_keypad = true,
            (&[], b'>') => self.application_keypad = false,
            (&[b'#'], b'8') => {
                for y in 0..self.rows {
                    self.grid.row_mut(y).fill(Cell {
                        kind: CellKind::Char('E'),
                        attrs: self.attrs,
                    });
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn osc_dispatch(&mut self, data: &[u8]) {
        self.osc(data);
    }

    fn apc_dispatch(&mut self, data: &[u8]) {
        if let Some(img) = self.kitty.handle_apc(data, self.cursor_x, self.cursor_y) {
            self.images.push(img);
            self.dirty = true;
        }
    }

    fn dcs_hook(&mut self, private: u8, params: &[u16], _intermediates: &[u8], final_byte: u8) {
        let _ = private;
        match final_byte {
            b'q' => self.sixel.hook(params, self.cursor_x, self.cursor_y),
            b'_' => self.kitty.hook(params),
            _ => {}
        }
    }

    fn dcs_put(&mut self, data: &[u8]) {
        if self.sixel.active {
            self.sixel.put(data);
        } else if self.kitty.active {
            self.kitty.put(data);
        }
    }

    fn dcs_unhook(&mut self) {
        if self.sixel.active {
            if let Some(img) = self.sixel.unhook() {
                self.images.push(img);
                self.dirty = true;
            }
        } else if self.kitty.active {
            if let Some(img) = self.kitty.unhook(self.cursor_x, self.cursor_y) {
                self.images.push(img);
                self.dirty = true;
            }
        }
    }
}
