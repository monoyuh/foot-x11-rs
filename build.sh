#!/bin/sh
# One-command build for foot-x11-rs.
set -e

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo not found; install Rust first (https://rustup.rs)" >&2
  exit 1
fi

if [ -r /etc/os-release ]; then
  . /etc/os-release
  case "$ID" in
    debian|ubuntu|linuxmint|pop)
      if command -v apt-get >/dev/null 2>&1; then
        sudo apt-get update -qq
        sudo apt-get install -y -qq pkg-config libxkbcommon-dev \
          libfreetype-dev libfontconfig1-dev libharfbuzz-dev
      fi
      ;;
    void)
      if command -v doas >/dev/null 2>&1; then
        doas xbps-install -S freetype-devel fontconfig-devel harfbuzz-devel
      elif command -v sudo >/dev/null 2>&1; then
        sudo xbps-install -S freetype-devel fontconfig-devel harfbuzz-devel
      fi
      ;;
    arch|manjaro)
      if command -v sudo >/dev/null 2>&1; then
        sudo pacman -S --noconfirm freetype2 fontconfig harfbuzz libxkbcommon
      fi
      ;;
    fedora)
      if command -v sudo >/dev/null 2>&1; then
        sudo dnf install -y freetype-devel fontconfig-devel harfbuzz-devel libxkbcommon-devel
      fi
      ;;
  esac
fi

cd "$(dirname "$0")"
cargo build --release
echo "Built: $(pwd)/target/release/foot-x11-rs"
