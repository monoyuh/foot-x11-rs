//! X11 connection, window and EWMH/ICCCM boilerplate.

use anyhow::{anyhow, Result};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    self, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, ImageOrder, PropMode,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::COPY_FROM_PARENT;

use crate::render::renderer::VisualInfo;

pub struct X11 {
    pub conn: RustConnection,
    pub screen_num: usize,
    pub window: u32,
    pub gc: u32,
    pub width: usize,
    pub height: usize,
    pub visual: VisualInfo,
    pub keysyms: Vec<Vec<u32>>,
    pub min_keycode: u8,
    pub wm_delete: u32,
    pub wm_protocols: u32,
    pub utf8_string: u32,
    pub clipboard_atom: u32,
    pub primary_atom: u32,
    pub targets_atom: u32,
    pub selection_data: Vec<u8>,
    pub pending_paste: Option<Vec<u8>>,
}

fn atom(conn: &RustConnection, name: &str) -> Result<u32> {
    Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

impl X11 {
    pub fn new(width: usize, height: usize, title: &str) -> Result<Self> {
        let (conn, screen_num) = x11rb::connect(None)?;
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let depth = screen.root_depth;
        let visual_id = screen.root_visual;

        let visual = screen
            .allowed_depths
            .iter()
            .find(|d| d.depth == depth)
            .and_then(|d| d.visuals.iter().find(|v| v.visual_id == visual_id))
            .ok_or_else(|| anyhow!("root visual not found"))?;
        let visual_info = VisualInfo {
            depth,
            red_mask: visual.red_mask,
            green_mask: visual.green_mask,
            blue_mask: visual.blue_mask,
            byte_order: if conn.setup().image_byte_order == ImageOrder::MSB_FIRST { 1 } else { 0 },
        };

        let window = conn.generate_id()?;
        let mask = EventMask::EXPOSURE
            | EventMask::KEY_PRESS
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::STRUCTURE_NOTIFY
            | EventMask::FOCUS_CHANGE
            | EventMask::LEAVE_WINDOW
            | EventMask::ENTER_WINDOW;
        conn.create_window(
            depth,
            window,
            root,
            0,
            0,
            width as u16,
            height as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            visual_id,
            &CreateWindowAux::default()
                .background_pixel(0x0011_1111)
                .border_pixel(0x0011_1111)
                .event_mask(mask),
        )?
        .check()?;

        let gc = conn.generate_id()?;
        conn.create_gc(
            gc,
            window,
            &xproto::CreateGCAux::default()
                .foreground(0)
                .graphics_exposures(0),
        )?
        .check()?;

        let wm_protocols = atom(&conn, "WM_PROTOCOLS")?;
        let wm_delete = atom(&conn, "WM_DELETE_WINDOW")?;
        let net_wm_name = atom(&conn, "_NET_WM_NAME")?;
        let utf8_string = atom(&conn, "UTF8_STRING")?;
        let clipboard_atom = atom(&conn, "CLIPBOARD")?;
        let primary_atom = atom(&conn, "PRIMARY")?;
        let targets_atom = atom(&conn, "TARGETS")?;

        conn.change_property32(
            PropMode::REPLACE,
            window,
            wm_protocols,
            AtomEnum::ATOM,
            &[wm_delete],
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            net_wm_name,
            utf8_string,
            title.as_bytes(),
        )?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title.as_bytes(),
        )?;
        conn.flush()?;

        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let mapping = conn
            .get_keyboard_mapping(min, max - min + 1)?
            .reply()?;
        let keysyms_per_key = mapping.keysyms_per_keycode as usize;
        let keysyms: Vec<Vec<u32>> = mapping
            .keysyms
            .chunks(keysyms_per_key.max(1))
            .map(|c| c.to_vec())
            .collect();

        conn.map_window(window)?;
        conn.flush()?;

        Ok(Self {
            conn,
            screen_num,
            window,
            gc,
            width,
            height,
            visual: visual_info,
            keysyms,
            min_keycode: min,
            wm_delete,
            wm_protocols,
            utf8_string,
            clipboard_atom,
            primary_atom,
            targets_atom,
            selection_data: Vec::new(),
            pending_paste: None,
        })
    }

    pub fn set_title(&self, title: &str) -> Result<()> {
        let net_wm_name = atom(&self.conn, "_NET_WM_NAME")?;
        self.conn.change_property8(
            PropMode::REPLACE,
            self.window,
            net_wm_name,
            self.utf8_string,
            title.as_bytes(),
        )?;
        self.conn.flush()?;
        Ok(())
    }

    pub fn set_selection(&mut self, which: u32, data: Vec<u8>) {
        self.selection_data = data;
        self.conn
            .set_selection_owner(self.window, which, x11rb::CURRENT_TIME)
            .ok();
        self.conn.flush().ok();
    }

    pub fn handle_selection_request(&self, ev: &xproto::SelectionRequestEvent) {
        let targets = if ev.target == self.targets_atom {
            vec![self.utf8_string, AtomEnum::STRING.into(), self.targets_atom]
        } else {
            vec![]
        };
        let (property, data) = if ev.target == self.targets_atom {
            (ev.property, bytemuck_u32(&targets))
        } else if ev.target == self.utf8_string || ev.target == AtomEnum::STRING.into() {
            if ev.selection == self.primary_atom || ev.selection == self.clipboard_atom {
                (ev.property, self.selection_data.clone())
            } else {
                (0, Vec::new())
            }
        } else {
            (0, Vec::new())
        };
        let _ = self.conn.selection_notify(
            ev.requestor,
            ev.time,
            ev.selection,
            if data.is_empty() { 0 } else { property },
            ev.target,
        );
        if !data.is_empty() && property != 0 {
            let _ = self.conn.change_property8(
                PropMode::REPLACE,
                ev.requestor,
                property,
                ev.target,
                &data,
            );
        }
        self.conn.flush().ok();
    }

    pub fn request_paste(&mut self) {
        self.pending_paste = None;
        self.conn
            .convert_selection(
                self.window,
                self.primary_atom,
                self.utf8_string,
                self.primary_atom,
                x11rb::CURRENT_TIME,
            )
            .ok();
        self.conn.flush().ok();
    }

    pub fn read_selection_notify(&mut self, ev: &xproto::SelectionNotifyEvent) {
        if ev.selection != self.primary_atom || ev.property == 0 {
            return;
        }
        if let Ok(reply) = self
            .conn
            .get_property(false, self.window, ev.property, AtomEnum::ANY, 0, 1 << 20)
            .and_then(|r| r.reply())
        {
            self.pending_paste = Some(reply.value);
            self.conn.delete_property(self.window, ev.property).ok();
        }
    }

    pub fn fd(&self) -> std::os::fd::RawFd {
        self.conn.get_file_descriptor()
    }
}

fn bytemuck_u32(v: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(v.len() * 4);
    for x in v {
        out.extend_from_slice(&x.to_ne_bytes());
    }
    out
}
