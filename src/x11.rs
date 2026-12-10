//! X11 connection, window and EWMH/ICCCM boilerplate.

use anyhow::{anyhow, Result};
use std::os::fd::AsRawFd;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    self, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, ImageOrder, PropMode,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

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
    pub primary_data: Vec<u8>,
    pub clipboard_data: Vec<u8>,
    pub paste_property: u32,
    pub pending_paste: Option<Vec<u8>>,
}

fn atom(conn: &RustConnection, name: &str) -> Result<u32> {
    Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
}

fn set_prop8(
    conn: &RustConnection,
    window: u32,
    property: u32,
    type_: u32,
    data: &[u8],
) -> Result<()> {
    let len = data.len() as u32;
    conn.change_property(PropMode::REPLACE, window, property, type_, 8, len, data)?
        .check()?;
    Ok(())
}

fn set_prop32(
    conn: &RustConnection,
    window: u32,
    property: u32,
    type_: u32,
    data: &[u32],
) -> Result<()> {
    let mut bytes = Vec::with_capacity(data.len() * 4);
    for v in data {
        bytes.extend_from_slice(&v.to_ne_bytes());
    }
    conn.change_property(
        PropMode::REPLACE,
        window,
        property,
        type_,
        32,
        data.len() as u32,
        &bytes,
    )?
    .check()?;
    Ok(())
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

        set_prop32(&conn, window, wm_protocols, AtomEnum::ATOM.into(), &[wm_delete])?;
        set_prop8(&conn, window, net_wm_name, utf8_string, title.as_bytes())?;
        set_prop8(
            &conn,
            window,
            AtomEnum::WM_NAME.into(),
            AtomEnum::STRING.into(),
            title.as_bytes(),
        )?;
        conn.flush()?;

        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let mapping = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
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
            primary_data: Vec::new(),
            clipboard_data: Vec::new(),
            paste_property: primary_atom,
            pending_paste: None,
        })
    }

    pub fn set_title(&self, title: &str) -> Result<()> {
        let net_wm_name = atom(&self.conn, "_NET_WM_NAME")?;
        set_prop8(&self.conn, self.window, net_wm_name, self.utf8_string, title.as_bytes())?;
        self.conn.flush()?;
        Ok(())
    }

    pub fn set_selection(&mut self, which: u32, data: Vec<u8>) {
        if which == self.clipboard_atom {
            self.clipboard_data = data;
        } else {
            self.primary_data = data;
        }
        let _ = self
            .conn
            .set_selection_owner(self.window, which, x11rb::CURRENT_TIME);
        self.conn.flush().ok();
    }

    pub fn handle_selection_request(&self, ev: &xproto::SelectionRequestEvent) {
        let (property, data) = if ev.target == self.targets_atom {
            let mut bytes = Vec::new();
            for v in [self.utf8_string, AtomEnum::STRING.into(), self.targets_atom] {
                bytes.extend_from_slice(&v.to_ne_bytes());
            }
            (ev.property, bytes)
        } else if ev.target == self.utf8_string || ev.target == AtomEnum::STRING.into() {
            let data: Vec<u8> = if ev.selection == self.primary_atom {
                self.primary_data.clone()
            } else if ev.selection == self.clipboard_atom {
                self.clipboard_data.clone()
            } else {
                Vec::new()
            };
            (ev.property, data)
        } else {
            (0, Vec::new())
        };

        let notify = xproto::SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: ev.time,
            requestor: ev.requestor,
            selection: ev.selection,
            target: ev.target,
            property: if data.is_empty() { 0 } else { property },
        };
        let bytes: [u8; 32] = notify.into();
        let _ = self.conn.send_event(false, ev.requestor, EventMask::NO_EVENT, bytes);
        if !data.is_empty() && property != 0 {
            let _ = self.conn.change_property(
                PropMode::REPLACE,
                ev.requestor,
                property,
                ev.target,
                8,
                data.len() as u32,
                &data,
            );
        }
        self.conn.flush().ok();
    }

    pub fn request_paste(&mut self, selection: u32) {
        self.pending_paste = None;
        self.paste_property = selection;
        let _ = self.conn.convert_selection(
            self.window,
            selection,
            self.utf8_string,
            xproto::Atom::from(selection),
            x11rb::CURRENT_TIME,
        );
        self.conn.flush().ok();
    }

    pub fn read_selection_notify(&mut self, ev: &xproto::SelectionNotifyEvent) {
        if ev.property != self.paste_property || ev.property == 0 {
            return;
        }
        let reply = self
            .conn
            .get_property(false, self.window, ev.property, AtomEnum::ANY, 0, 1 << 20)
            .ok()
            .and_then(|c| c.reply().ok());
        if let Some(reply) = reply {
            self.pending_paste = Some(reply.value);
            let _ = self.conn.delete_property(self.window, ev.property);
        }
    }

    pub fn fd(&self) -> std::os::fd::RawFd {
        self.conn.stream().as_raw_fd()
    }
}
