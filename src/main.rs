mod config;
mod image;
mod input;
mod pty;
mod render;
mod terminal;
mod types;
mod x11;

use std::os::fd::AsRawFd;

use anyhow::Result;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::Event;

use config::Config;
use input::{mouse_sequence, MouseKind};
use pty::Pty;
use render::font::Fonts;
use render::renderer::Renderer;
use terminal::selection::Point;
use terminal::Terminal;
use x11::X11;

struct Args {
    config: Option<String>,
    command: Vec<String>,
    font: Option<String>,
    font_size: Option<u32>,
    title: Option<String>,
    geometry: Option<(u16, u16)>,
}

fn parse_args() -> Args {
    let mut args = Args {
        config: None,
        command: Vec::new(),
        font: None,
        font_size: None,
        title: None,
        geometry: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-c" | "--config" => args.config = it.next(),
            "--font" => args.font = it.next(),
            "--font-size" => args.font_size = it.next().and_then(|s| s.parse().ok()),
            "--title" => args.title = it.next(),
            "-g" | "--geometry" => {
                if let Some(g) = it.next() {
                    if let Some((c, r)) = g.split_once('x') {
                        args.geometry = Some((c.parse().unwrap_or(80), r.parse().unwrap_or(24)));
                    }
                }
            }
            "-e" => {
                args.command.extend(it);
                break;
            }
            "-h" | "--help" => {
                println!("foot-x11-rs [OPTIONS] [-e COMMAND ...]\n\n  -c, --config PATH     configuration file\n      --font PATTERN    font family\n      --font-size N     font size in pixels\n      --title TITLE     window title\n  -g, --geometry CxR    terminal size in cells\n  -e COMMAND            command to execute");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown argument: {}", other);
            }
        }
    }
    args
}

fn grid_row(term: &Terminal, screen_row: usize) -> usize {
    if term.grid.view_offset == 0 {
        screen_row
    } else {
        term.grid.scrollback.len() - term.grid.view_offset + screen_row
    }
}

fn hyperlink_at(term: &Terminal, col: usize, row: usize) -> Option<String> {
    let cell = term.grid.displayed_line(row).get(col)?;
    let key = cell.attrs.hyperlink?;
    term.hyperlinks.get(&key).map(|(uri, _)| uri.clone())
}

fn mouse_col_row(x: &X11, px: i16, py: i16, cw: usize, ch: usize) -> (u16, u16) {
    let col = (px.max(0) as usize / cw.max(1)).min(x.width / cw.max(1));
    let row = (py.max(0) as usize / ch.max(1)).min(x.height / ch.max(1));
    (col as u16, row as u16)
}

fn main() -> Result<()> {
    env_logger::init();
    let args = parse_args();

    let mut cfg = Config::load(args.config.map(std::path::PathBuf::from))?;
    if let Some(f) = args.font {
        cfg.font_family = f;
    }
    if let Some(s) = args.font_size {
        cfg.font_size = s;
    }
    if let Some(t) = args.title {
        cfg.title = t;
    }
    if let Some((c, r)) = args.geometry {
        cfg.columns = c;
        cfg.rows = r;
    }
    if let Some(dir) = cfg.working_directory.clone() {
        std::env::set_current_dir(dir).ok();
    }

    let fonts = Fonts::new(&cfg.font_family, cfg.font_size, cfg.dpi)?;
    let (cw, ch) = (fonts.cell_width.max(1), fonts.cell_height.max(1));
    let (cols, rows) = (cfg.columns as usize, cfg.rows as usize);
    let width = cols * cw;
    let height = rows * ch;

    let mut x = X11::new(width, height, &cfg.title)?;
    let mut renderer = Renderer::new(&cfg, &x.visual, width, height)?;
    let mut pty = Pty::new(&args.command, cols as u16, rows as u16)?;
    let mut term = Terminal::new(cols, rows, &cfg);
    term.kitty.set_cell_size(cw, ch);

    let mut fds = [
        libc::pollfd {
            fd: pty.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: x.fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let mut last_blink = std::time::Instant::now();
    let mut focused = true;
    let mut last_title = cfg.title.clone();

    let mut should_exit = false;
    while !pty.try_wait().is_some() && !should_exit {
        let n = unsafe {
            libc::poll(
                fds.as_mut_ptr(),
                fds.len() as libc::nfds_t,
                200,
            )
        };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err.into());
        }

        if fds[0].revents & libc::POLLIN != 0 {
            let mut buf = [0u8; 8192];
            match pty.read(&mut buf) {
                Ok(0) => {}
                Ok(n) => term.feed(&buf[..n]),
                Err(e) => return Err(e),
            }
            if let Some(resp) = term.take_device_response() {
                pty.write_all(&resp)?;
            }
            if let Some(clip) = term.clipboard.take() {
                x.set_selection(x.clipboard_atom, clip.into_bytes());
            }
            if term.title != last_title {
                x.set_title(&term.title)?;
                last_title = term.title.clone();
            }
        }

        if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            let mut buf = [0u8; 8192];
            if let Ok(n) = pty.read(&mut buf) {
                if n > 0 {
                    term.feed(&buf[..n]);
                }
            }
        }

        while let Some(ev) = x.conn.poll_for_event()? {
            match ev {
                Event::KeyPress(ev) => {
                    let state = ev.state.bits();
                    let keysym = input::keysym_for(&x, ev.detail, state);
                    match input::shortcut(keysym, state) {
                        Some(input::Shortcut::Copy) => {
                            let text = term.selection.text(&term.grid);
                            if !text.is_empty() {
                                x.set_selection(x.clipboard_atom, text.clone().into_bytes());
                                x.set_selection(x.primary_atom, text.into_bytes());
                            }
                        }
                        Some(input::Shortcut::Paste) => x.request_paste(x.clipboard_atom),
                        None => {
                            let seq = input::key_sequence(&x, ev.detail, state, &term);
                            if !seq.is_empty() {
                                pty.write_all(&seq)?;
                            }
                        }
                    }
                }
                Event::ButtonPress(ev) => {
                    let (col, row) = mouse_col_row(&x, ev.event_x, ev.event_y, cw, ch);
                    match ev.detail {
                        4 | 5 => {
                            if term.mouse_mode.enabled() {
                                let kind = if ev.detail == 4 { MouseKind::ScrollUp } else { MouseKind::ScrollDown };
                                let seq = mouse_sequence(kind, 0, col, row, ev.state.bits(), term.mouse_mode.sgr());
                                pty.write_all(&seq)?;
                            } else {
                                if ev.detail == 4 {
                                    term.grid.scroll_up_view(3);
                                } else {
                                    term.grid.scroll_down_view(3);
                                }
                                term.dirty = true;
                            }
                        }
                        2 => {
                            if term.mouse_mode.enabled() {
                                let seq = mouse_sequence(MouseKind::Press, 2, col, row, ev.state.bits(), term.mouse_mode.sgr());
                                pty.write_all(&seq)?;
                            } else {
                                x.request_paste(x.primary_atom);
                            }
                        }
                        1 => {
                            if term.mouse_mode.enabled() {
                                let seq = mouse_sequence(MouseKind::Press, 1, col, row, ev.state.bits(), term.mouse_mode.sgr());
                                pty.write_all(&seq)?;
                            } else if ev.state.bits() & 4 != 0 {
                                if let Some(uri) = hyperlink_at(&term, col as usize, row as usize) {
                                    std::process::Command::new("xdg-open").arg(uri).spawn().ok();
                                }
                            } else {
                                term.selection.begin(Point { row: grid_row(&term, row as usize), col: col as usize });
                                term.dirty = true;
                            }
                        }
                        3 => {
                            if term.mouse_mode.enabled() {
                                let seq = mouse_sequence(MouseKind::Press, 3, col, row, ev.state.bits(), term.mouse_mode.sgr());
                                pty.write_all(&seq)?;
                            }
                        }
                        _ => {}
                    }
                }
                Event::ButtonRelease(ev) => {
                    let (col, row) = mouse_col_row(&x, ev.event_x, ev.event_y, cw, ch);
                    if term.mouse_mode.enabled() {
                        let seq = mouse_sequence(MouseKind::Release, ev.detail, col, row, ev.state.bits(), term.mouse_mode.sgr());
                        pty.write_all(&seq)?;
                    } else if ev.detail == 1 && term.selection.selecting {
                        term.selection.finish();
                        let text = term.selection.text(&term.grid);
                        if !text.is_empty() {
                            x.set_selection(x.clipboard_atom, text.clone().into_bytes());
                            x.set_selection(x.primary_atom, text.into_bytes());
                        }
                        term.dirty = true;
                    }
                }
                Event::MotionNotify(ev) => {
                    let (col, row) = mouse_col_row(&x, ev.event_x, ev.event_y, cw, ch);
                    if term.selection.selecting {
                        term.selection.update(Point { row: grid_row(&term, row as usize), col: col as usize });
                        term.dirty = true;
                    } else if term.mouse_mode.enabled() {
                        let seq = mouse_sequence(MouseKind::Motion, 0, col, row, ev.state.bits(), term.mouse_mode.sgr());
                        pty.write_all(&seq)?;
                    }
                }
                Event::Expose(_) => term.dirty = true,
                Event::ConfigureNotify(ev) => {
                    if ev.width as usize != x.width || ev.height as usize != x.height {
                        let new_cols = (ev.width as usize / cw.max(1)).max(1);
                        let new_rows = (ev.height as usize / ch.max(1)).max(1);
                        x.width = ev.width as usize;
                        x.height = ev.height as usize;
                        renderer.resize(x.width, x.height);
                        term.resize(new_cols, new_rows);
                        pty.set_size(new_rows as u16, new_cols as u16);
                        term.dirty = true;
                    }
                }
                Event::ClientMessage(ev) => {
                    if ev.data.as_data32().first() == Some(&x.wm_delete) {
                        should_exit = true;
                    }
                }
                Event::SelectionRequest(ev) => x.handle_selection_request(&ev),
                Event::SelectionNotify(ev) => x.read_selection_notify(&ev),
                Event::FocusIn(_) => {
                    focused = true;
                    if term.focus_tracking {
                        pty.write_all(b"\x1b[I")?;
                    }
                }
                Event::FocusOut(_) => {
                    focused = false;
                    if term.focus_tracking {
                        pty.write_all(b"\x1b[O")?;
                    }
                }
                Event::MappingNotify(_) => {}
                _ => {}
            }
            if should_exit {
                break;
            }
        }

        if let Some(paste) = x.pending_paste.take() {
            if term.bracketed_paste {
                pty.write_all(b"\x1b[200~")?;
                pty.write_all(&paste)?;
                pty.write_all(b"\x1b[201~")?;
            } else {
                pty.write_all(&paste)?;
            }
        }

        if last_blink.elapsed() > std::time::Duration::from_millis(600) {
            renderer.toggle_blink();
            last_blink = std::time::Instant::now();
            term.dirty = true;
        }

        if term.bell {
            term.bell = false;
            x.conn.bell(0)?;
        }

        if term.dirty {
            renderer.draw(&x.conn, x.window, x.gc, &mut term)?;
        }
        x.conn.flush()?;
        let _ = focused;
    }

    Ok(())
}
