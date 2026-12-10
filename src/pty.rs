//! PTY and child process management.

use anyhow::{anyhow, Result};
use std::ffi::CString;
use std::os::fd::{AsRawFd, RawFd};

pub struct Pty {
    pub master: RawFd,
    pub pid: libc::pid_t,
    exited: bool,
}

impl Pty {
    pub fn new(command: &[String], cols: u16, rows: u16) -> Result<Self> {
        let mut master: libc::c_int = -1;
        let mut slave: libc::c_int = -1;
        let ret = unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if ret != 0 {
            return Err(anyhow!("openpty failed: {}", std::io::Error::last_os_error()));
        }

        let command: Vec<String> = if command.is_empty() {
            vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into())]
        } else {
            command.to_vec()
        };

        let pid = unsafe { libc::fork() };
        if pid < 0 {
            return Err(anyhow!("fork failed: {}", std::io::Error::last_os_error()));
        }

        if pid == 0 {
            unsafe {
                libc::setsid();
                libc::login_tty(slave);

                libc::setenv(
                    c"TERM".as_ptr(),
                    c"xterm-256color".as_ptr(),
                    1,
                );
                libc::setenv(
                    c"COLORTERM".as_ptr(),
                    c"truecolor".as_ptr(),
                    1,
                );
                if let Ok(home) = std::env::var("HOME") {
                    if let Ok(h) = CString::new(home) {
                        libc::setenv(c"HOME".as_ptr(), h.as_ptr(), 1);
                    }
                }

                let c_args: Vec<CString> = command
                    .iter()
                    .filter_map(|a| CString::new(a.as_str()).ok())
                    .collect();
                if c_args.is_empty() {
                    libc::_exit(127);
                }
                let mut argv: Vec<*const libc::c_char> =
                    c_args.iter().map(|a| a.as_ptr()).collect();
                argv.push(std::ptr::null());
                libc::execvp(c_args[0].as_ptr(), argv.as_ptr());
                libc::_exit(127);
            }
        }

        unsafe { libc::close(slave) };

        let flags = unsafe { libc::fcntl(master, libc::F_GETFL, 0) };
        if flags >= 0 {
            unsafe { libc::fcntl(master, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }

        let mut pty = Self {
            master,
            pid,
            exited: false,
        };
        pty.set_size(rows, cols);
        Ok(pty)
    }

    pub fn set_size(&mut self, rows: u16, cols: u16) {
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(self.master, libc::TIOCSWINSZ, &ws);
        }
    }

    /// Non-blocking read. Returns Ok(0) when no data is available.
    pub fn read(&self, buf: &mut [u8]) -> Result<usize> {
        let n = unsafe {
            libc::read(
                self.master,
                buf.as_mut_ptr() as *mut libc::c_void,
                buf.len(),
            )
        };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::WouldBlock || err.raw_os_error() == Some(libc::EIO)
            {
                return Ok(0);
            }
            return Err(err.into());
        }
        Ok(n as usize)
    }

    pub fn write_all(&self, data: &[u8]) -> Result<()> {
        let mut off = 0;
        while off < data.len() {
            let n = unsafe {
                libc::write(
                    self.master,
                    data[off..].as_ptr() as *const libc::c_void,
                    data.len() - off,
                )
            };
            if n < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::WouldBlock {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    continue;
                }
                return Err(err.into());
            }
            off += n as usize;
        }
        Ok(())
    }

    pub fn try_wait(&mut self) -> Option<i32> {
        if self.exited {
            return None;
        }
        let mut status: libc::c_int = 0;
        let r = unsafe { libc::waitpid(self.pid, &mut status, libc::WNOHANG) };
        if r == self.pid {
            self.exited = true;
            Some(status)
        } else {
            None
        }
    }

    pub fn has_exited(&self) -> bool {
        self.exited
    }
}

impl AsRawFd for Pty {
    fn as_raw_fd(&self) -> RawFd {
        self.master
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        unsafe {
            if !self.exited {
                libc::kill(self.pid, libc::SIGHUP);
                let mut status: libc::c_int = 0;
                libc::waitpid(self.pid, &mut status, 0);
            }
            libc::close(self.master);
        }
    }
}
