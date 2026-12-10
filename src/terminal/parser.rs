//! A VT500-style escape-sequence parser (Paul Williams' state machine), with
//! UTF-8 decoding and support for CSI, OSC and DCS (sixel/kitty images).

pub trait Processor {
    fn print(&mut self, c: char);
    fn execute(&mut self, c: u8);
    fn csi_dispatch(&mut self, private: u8, params: &[u16], intermediates: &[u8], final_byte: u8);
    fn esc_dispatch(&mut self, intermediates: &[u8], final_byte: u8);
    fn osc_dispatch(&mut self, data: &[u8]);
    fn apc_dispatch(&mut self, data: &[u8]);
    fn dcs_hook(&mut self, private: u8, params: &[u16], intermediates: &[u8], final_byte: u8);
    fn dcs_put(&mut self, data: &[u8]);
    fn dcs_unhook(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParameter,
    CsiIntermediate,
    CsiIgnore,
    OscString,
    ApcString,
    DcsEntry,
    DcsParameter,
    DcsIntermediate,
    DcsPassthrough,
    DcsIgnore,
    DcsEscape,
    Scs,
}

pub struct Parser {
    state: State,
    params: Vec<u8>,
    intermediates: Vec<u8>,
    private: u8,
    osc: Vec<u8>,
    apc: Vec<u8>,
    dcs: Vec<u8>,
    utf8: Vec<u8>,
    osc_esc: bool,
    apc_esc: bool,
    dcs_esc: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self::new()
    }
}

impl Parser {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            params: Vec::with_capacity(16),
            intermediates: Vec::with_capacity(2),
            private: 0,
            osc: Vec::with_capacity(64),
            apc: Vec::with_capacity(64),
            dcs: Vec::with_capacity(256),
            utf8: Vec::with_capacity(4),
            osc_esc: false,
            apc_esc: false,
            dcs_esc: false,
        }
    }

    fn parsed_params(&self) -> Vec<u16> {
        let mut out = Vec::with_capacity(8);
        for part in self.params.split(|&b| b == b';') {
            let mut value: u32 = 0;
            let mut any = false;
            for &b in part {
                if b == b':' {
                    continue;
                }
                if b.is_ascii_digit() {
                    any = true;
                    value = value.saturating_mul(10).saturating_add((b - b'0') as u32);
                }
            }
            out.push(if any { value.min(u16::MAX as u32) as u16 } else { 0 });
        }
        out
    }

    fn clear(&mut self) {
        self.params.clear();
        self.intermediates.clear();
        self.private = 0;
    }

    pub fn feed<P: Processor>(&mut self, bytes: &[u8], proc: &mut P) {
        for &b in bytes {
            self.step(b, proc);
        }
    }

    fn step<P: Processor>(&mut self, b: u8, proc: &mut P) {
        use State::*;

        // C1 8-bit controls, accepted everywhere except inside strings.
        if matches!(self.state, OscString | ApcString | DcsPassthrough | DcsEscape)
            || !self.utf8.is_empty()
        {
            // handled below
        } else if b == 0x9f {
            self.apc.clear();
            self.apc_esc = false;
            self.state = ApcString;
            return;
        } else if b == 0x9b {
            self.clear();
            self.state = CsiEntry;
            return;
        } else if b == 0x9d {
            self.osc.clear();
            self.osc_esc = false;
            self.state = OscString;
            return;
        } else if b == 0x90 {
            self.clear();
            self.dcs.clear();
            self.dcs_esc = false;
            self.state = DcsEntry;
            return;
        }

        match self.state {
            Ground => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => {
                        self.utf8.clear();
                        proc.execute(b);
                    }
                    0x18 | 0x1a => {
                        self.utf8.clear();
                        proc.execute(b);
                        self.state = Ground;
                    }
                    0x1b => {
                        self.utf8.clear();
                        self.state = Escape;
                    }
                    0x20..=0x7e => {
                        self.utf8.clear();
                        proc.print(b as char);
                    }
                    0x7f => self.utf8.clear(),
                    0x80..=0xff => {
                        self.utf8.push(b);
                        self.try_utf8(proc);
                    }
                }
            }

            Escape => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => proc.execute(b),
                    0x1b => {}
                    0x28..=0x2b => {
                        self.intermediates.clear();
                        self.intermediates.push(b);
                        self.state = Scs;
                    }
                    0x20..=0x2f => {
                        self.intermediates.clear();
                        self.intermediates.push(b);
                        self.state = EscapeIntermediate;
                    }
                    0x5b => {
                        self.clear();
                        self.state = CsiEntry;
                    }
                    0x5d => {
                        self.osc.clear();
                        self.osc_esc = false;
                        self.state = OscString;
                    }
                    0x50 => {
                        self.clear();
                        self.dcs.clear();
                        self.dcs_esc = false;
                        self.state = DcsEntry;
                    }
                    0x5f => {
                        self.apc.clear();
                        self.apc_esc = false;
                        self.state = ApcString;
                    }
                    0x30..=0x7e => {
                        proc.esc_dispatch(&[], b);
                        self.state = Ground;
                    }
                    0x7f => {}
                    _ => self.state = Ground,
                }
            }

            EscapeIntermediate => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => proc.execute(b),
                    0x1b => self.state = Escape,
                    0x20..=0x2f => self.intermediates.push(b),
                    0x30..=0x7e => {
                        let ints = self.intermediates.clone();
                        proc.esc_dispatch(&ints, b);
                        self.state = Ground;
                    }
                    0x7f => {}
                    _ => self.state = Ground,
                }
            }

            CsiEntry => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => proc.execute(b),
                    0x1b => self.state = Escape,
                    0x20..=0x2f => {
                        self.intermediates.push(b);
                        self.state = CsiIntermediate;
                    }
                    0x3c..=0x3f => {
                        self.private = b;
                        self.state = CsiParameter;
                    }
                    0x30..=0x3b => {
                        self.params.push(b);
                        self.state = CsiParameter;
                    }
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.csi_dispatch(self.private, &p, &ints, b);
                        self.state = Ground;
                    }
                    0x7f => {}
                    _ => {}
                }
            }

            CsiParameter => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => proc.execute(b),
                    0x1b => self.state = Escape,
                    0x30..=0x3b => self.params.push(b),
                    0x20..=0x2f => self.state = CsiIntermediate,
                    0x3c..=0x3f => self.state = CsiIgnore,
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.csi_dispatch(self.private, &p, &ints, b);
                        self.state = Ground;
                    }
                    0x7f => {}
                    _ => {}
                }
            }

            CsiIntermediate => {
                match b {
                    0x00..=0x17 | 0x19 | 0x1c..=0x1f => proc.execute(b),
                    0x1b => self.state = Escape,
                    0x20..=0x2f => self.intermediates.push(b),
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.csi_dispatch(self.private, &p, &ints, b);
                        self.state = Ground;
                    }
                    0x7f => {}
                    _ => {}
                }
            }

            CsiIgnore => {
                if (0x40..=0x7e).contains(&b) {
                    self.state = Ground;
                }
            }

            OscString => {
                if self.osc_esc {
                    self.osc_esc = false;
                    if b == b'\\' {
                        let data = self.osc.clone();
                        proc.osc_dispatch(&data);
                        self.state = Ground;
                    } else {
                        self.osc.push(b'\\');
                        self.osc.push(b);
                    }
                } else {
                    match b {
                        0x07 => {
                            let data = self.osc.clone();
                            proc.osc_dispatch(&data);
                            self.state = Ground;
                        }
                        0x1b => self.osc_esc = true,
                        0x9c => {
                            let data = self.osc.clone();
                            proc.osc_dispatch(&data);
                            self.state = Ground;
                        }
                        0x00..=0x06 | 0x08..=0x1a | 0x1c..=0x1f => {}
                        _ => self.osc.push(b),
                    }
                }
            }

            ApcString => {
                if self.apc_esc {
                    self.apc_esc = false;
                    if b == b'\\' {
                        let data = self.apc.clone();
                        proc.apc_dispatch(&data);
                        self.state = Ground;
                    } else {
                        self.apc.push(b'\\');
                        self.apc.push(b);
                    }
                } else {
                    match b {
                        0x1b => self.apc_esc = true,
                        0x9c => {
                            let data = self.apc.clone();
                            proc.apc_dispatch(&data);
                            self.state = Ground;
                        }
                        0x00..=0x06 | 0x08..=0x1a | 0x1c..=0x1f => {}
                        _ => self.apc.push(b),
                    }
                }
            }

            DcsEntry => {
                match b {
                    0x1b => self.state = DcsEscape,
                    0x3c..=0x3f => {
                        self.private = b;
                        self.state = DcsParameter;
                    }
                    0x30..=0x3b => {
                        self.params.push(b);
                        self.state = DcsParameter;
                    }
                    0x20..=0x2f => {
                        self.intermediates.push(b);
                        self.state = DcsIntermediate;
                    }
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.dcs_hook(self.private, &p, &ints, b);
                        self.state = DcsPassthrough;
                    }
                    _ => {}
                }
            }

            DcsParameter => {
                match b {
                    0x1b => self.state = DcsEscape,
                    0x30..=0x3b => self.params.push(b),
                    0x20..=0x2f => self.state = DcsIntermediate,
                    0x3c..=0x3f => self.state = DcsIgnore,
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.dcs_hook(self.private, &p, &ints, b);
                        self.state = DcsPassthrough;
                    }
                    _ => {}
                }
            }

            DcsIntermediate => {
                match b {
                    0x1b => self.state = DcsEscape,
                    0x20..=0x2f => self.intermediates.push(b),
                    0x40..=0x7e => {
                        let p = self.parsed_params();
                        let ints = self.intermediates.clone();
                        proc.dcs_hook(self.private, &p, &ints, b);
                        self.state = DcsPassthrough;
                    }
                    _ => {}
                }
            }

            DcsPassthrough => {
                if self.dcs_esc {
                    self.dcs_esc = false;
                    if b == b'\\' {
                        if !self.dcs.is_empty() {
                            let data = self.dcs.clone();
                            proc.dcs_put(&data);
                            self.dcs.clear();
                        }
                        proc.dcs_unhook();
                        self.state = Ground;
                    } else {
                        self.dcs.push(b'\x1b');
                        self.dcs.push(b);
                    }
                } else {
                    match b {
                        0x1b => self.dcs_esc = true,
                        0x9c => {
                            if !self.dcs.is_empty() {
                                let data = self.dcs.clone();
                                proc.dcs_put(&data);
                                self.dcs.clear();
                            }
                            proc.dcs_unhook();
                            self.state = Ground;
                        }
                        0x00..=0x06 | 0x08..=0x1a | 0x1c..=0x1f => {}
                        _ => self.dcs.push(b),
                    }
                }
            }

            DcsIgnore => {
                if b == 0x1b {
                    self.state = DcsEscape;
                }
            }

            DcsEscape => {
                if b == b'\\' {
                    proc.dcs_unhook();
                    self.state = Ground;
                } else {
                    self.state = DcsIgnore;
                }
            }

            Scs => {
                self.state = Ground;
            }
        }
    }

    fn try_utf8<P: Processor>(&mut self, proc: &mut P) {
        match std::str::from_utf8(&self.utf8) {
            Ok(s) => {
                if let Some(c) = s.chars().next() {
                    proc.print(c);
                }
                self.utf8.clear();
                self.state = State::Ground;
            }
            Err(e) => {
                if e.error_len().is_none() && self.utf8.len() < 4 {
                    return;
                }
                proc.print(self.utf8[0] as char);
                self.utf8.clear();
                self.state = State::Ground;
            }
        }
    }
}
