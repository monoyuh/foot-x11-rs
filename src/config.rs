//! Configuration loading. Foot-style INI files are valid TOML, so we use the
//! `toml` crate directly with serde defaults.

use anyhow::{Context, Result};
use serde::Deserialize;
use std::path::PathBuf;

use crate::types::Rgb;

fn default_font_family() -> String {
    "monospace".into()
}
fn default_font_size() -> u32 {
    12
}
fn default_shell() -> Option<String> {
    None
}
fn default_scrollback() -> usize {
    10000
}
fn default_cols() -> u16 {
    80
}
fn default_rows() -> u16 {
    24
}
fn default_dpi() -> f32 {
    96.0
}
fn default_opacity() -> f32 {
    1.0
}
fn default_cursor_style() -> String {
    "block".into()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Config {
    pub font: String,
    #[serde(alias = "font-size")]
    pub font_size: u32,
    #[serde(alias = "font-family")]
    pub font_family: String,
    pub shell: Option<String>,
    #[serde(alias = "working-directory")]
    pub working_directory: Option<String>,
    pub scrollback: usize,
    pub columns: u16,
    pub rows: u16,
    pub dpi: f32,
    pub opacity: f32,
    #[serde(alias = "cursor-style")]
    pub cursor_style: String,
    #[serde(alias = "cursor-blink")]
    pub cursor_blink: bool,
    pub title: String,
    #[serde(alias = "notify-focus-inhibit")]
    pub notify_focus_inhibit: bool,

    pub colors: Colors,
    pub cursor: CursorColors,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct Colors {
    #[serde(alias = "foreground")]
    pub fg: String,
    #[serde(alias = "background")]
    pub bg: String,
    pub regular0: String,
    pub regular1: String,
    pub regular2: String,
    pub regular3: String,
    pub regular4: String,
    pub regular5: String,
    pub regular6: String,
    pub regular7: String,
    pub bright0: String,
    pub bright1: String,
    pub bright2: String,
    pub bright3: String,
    pub bright4: String,
    pub bright5: String,
    pub bright6: String,
    pub bright7: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default)]
pub struct CursorColors {
    pub text: String,
    pub cursor: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            font: format!("{}:size={}", default_font_family(), default_font_size()),
            font_size: default_font_size(),
            font_family: default_font_family(),
            shell: default_shell(),
            working_directory: None,
            scrollback: default_scrollback(),
            columns: default_cols(),
            rows: default_rows(),
            dpi: default_dpi(),
            opacity: default_opacity(),
            cursor_style: default_cursor_style(),
            cursor_blink: false,
            title: "foot".into(),
            notify_focus_inhibit: false,
            colors: Colors::default(),
            cursor: CursorColors::default(),
        }
    }
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            fg: "d0cfce".into(),
            bg: "111111".into(),
            regular0: "121212".into(),
            regular1: "d73f4a".into(),
            regular2: "62b54e".into(),
            regular3: "d7b84a".into(),
            regular4: "4589d4".into(),
            regular5: "b86cd2".into(),
            regular6: "2ac1c1".into(),
            regular7: "d0cfce".into(),
            bright0: "646464".into(),
            bright1: "ff6161".into(),
            bright2: "83d974".into(),
            bright3: "ffe766".into(),
            bright4: "6aa9f7".into(),
            bright5: "d68aea".into(),
            bright6: "7bf0f0".into(),
            bright7: "ffffff".into(),
        }
    }
}

impl Default for CursorColors {
    fn default() -> Self {
        Self {
            text: "111111".into(),
            cursor: "d0cfce".into(),
        }
    }
}

/// Parse a #rrggbb / rrggbb string into an RGB triple.
pub fn parse_color(s: &str) -> Rgb {
    let s = s.trim_start_matches('#');
    if s.len() >= 6 {
        let r = u8::from_str_radix(&s[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&s[2..4], 16).unwrap_or(0);
        let b = u8::from_str_radix(&s[4..6], 16).unwrap_or(0);
        Rgb::new(r, g, b)
    } else {
        Rgb::default()
    }
}

impl Config {
    /// Load from an explicit path, or from $XDG_CONFIG_HOME/foot/foot.ini,
    /// falling back to ~/.config/foot/foot.ini. Missing files are not errors.
    pub fn load(path: Option<PathBuf>) -> Result<Self> {
        let path = path.or_else(|| {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
                .map(|p| p.join("foot/foot.ini"))
        });

        let mut cfg = Config::default();
        if let Some(path) = path {
            if path.exists() {
                let text = std::fs::read_to_string(&path)
                    .with_context(|| format!("reading config {:?}", path))?;
                let text = normalize_foot_ini(&text);
                cfg = toml::from_str(&text)
                    .with_context(|| format!("parsing config {:?}", path))?;
            }
        }
        Ok(cfg)
    }

    pub fn palette(&self) -> [Rgb; 16] {
        let c = &self.colors;
        [
            parse_color(&c.regular0),
            parse_color(&c.regular1),
            parse_color(&c.regular2),
            parse_color(&c.regular3),
            parse_color(&c.regular4),
            parse_color(&c.regular5),
            parse_color(&c.regular6),
            parse_color(&c.regular7),
            parse_color(&c.bright0),
            parse_color(&c.bright1),
            parse_color(&c.bright2),
            parse_color(&c.bright3),
            parse_color(&c.bright4),
            parse_color(&c.bright5),
            parse_color(&c.bright6),
            parse_color(&c.bright7),
        ]
    }

    pub fn fg(&self) -> Rgb {
        parse_color(&self.colors.fg)
    }
    pub fn bg(&self) -> Rgb {
        parse_color(&self.colors.bg)
    }
}

/// Foot's INI files allow bare string values, which strict TOML rejects.
/// Quote bare values and strip `#` comments before handing the text to the
/// TOML parser.
fn normalize_foot_ini(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    for line in text.lines() {
        let mut quote: Option<char> = None;
        let mut cut = line.len();
        for (i, c) in line.char_indices() {
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == '#' => {
                    cut = i;
                    break;
                }
                _ => {}
            }
        }
        let line = &line[..cut];
        if let Some((key, value)) = line.split_once('=') {
            let v = value.trim();
            let needs_quotes = !v.is_empty()
                && !v.starts_with('"')
                && !v.starts_with('\'')
                && !v.starts_with('[')
                && !v.starts_with('{')
                && !v.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                && v != "true"
                && v != "false";
            if needs_quotes {
                let escaped = v.replace('\\', "\\\\").replace('"', "\\\"");
                out.push_str(key);
                out.push_str(" = \"");
                out.push_str(&escaped);
                out.push_str("\"\n");
            } else {
                out.push_str(line);
                out.push('\n');
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}
