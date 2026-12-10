# foot-x11-rs

A Foot-inspired terminal emulator for X11, written in Rust. It uses a
hand-written VT parser, `x11rb` for X11, FreeType/fontconfig for text and
renders everything in software into a single X image per frame.

## Build (one command)

```sh
git clone https://github.com/monoyuh/foot-x11-rs.git && cd foot-x11-rs && ./build.sh
```

Or, from a checkout:

```sh
cargo build --release
```

The binary is at `target/release/foot-x11-rs`.

### Debian / Ubuntu dependencies

```sh
sudo apt install cargo build-essential pkg-config \
  libxkbcommon-dev libfreetype-dev libfontconfig1-dev libharfbuzz-dev
```

### Void Linux dependencies

```sh
doas xbps-install -S cargo freetype-devel fontconfig-devel harfbuzz-devel
```

## Run

```sh
./target/release/foot-x11-rs
./target/release/foot-x11-rs -e btop
./target/release/foot-x11-rs --font "DejaVu Sans Mono" --font-size 13 -g 120x36
```

Options:

- `-c, --config PATH` — config file (default `$XDG_CONFIG_HOME/foot/foot.ini`)
- `--font FAMILY`, `--font-size N`, `--title TITLE`
- `-g, --geometry COLSxROWS`
- `-e COMMAND [ARGS...]` — command to run instead of `$SHELL`

## Features

- VT500-style parser: UTF-8, CSI, OSC, DCS, APC; 256/truecolor, SGR styles,
  alt screen, scrollback, insert/delete, tab stops, mouse (X10/SGR) and
  focus tracking.
- FreeType glyph cache with fontconfig discovery, bold/italic faces, wide CJK
  cells, underline/strikethrough, cursor styles.
- Mouse text selection with PRIMARY/CLIPBOARD, middle-click and `Ctrl+Shift+V`
  paste, `Ctrl+Shift+C` copy, `Ctrl+click` on OSC 8 hyperlinks.
- OSC 8 hyperlinks, OSC 52 clipboard, OSC 0/2 title, OSC 4 palette.
- Image protocols: sixel and kitty graphics (RGB/RGBA/PNG).
- Foot-style `foot.ini` parsing (bare values allowed), configurable colors,
  font, geometry, scrollback and shell.
- Resizes live (X ConfigureNotify -> PTY winsize), bracketed paste, bell.

## Install

```sh
cargo build --release
install -Dm755 target/release/foot-x11-rs ~/.local/bin/foot-x11-rs
```

A desktop entry is provided at `foot-x11-rs.desktop`.

## Notes

This is a from-scratch reimplementation inspired by foot, not a literal port
of its C source. Some features remain partial (text shaping, advanced kitty
transmission modes, server mode).
