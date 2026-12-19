#!/bin/bash
# One-time S1 setup for user grokbot (user-level only, no sudo):
#  - Rust via rustup in ~/.cargo (already done if ~/.cargo/bin/cargo exists)
#  - Python venv in tools/venv with Pillow + fontTools for the PNG renders (Homebrew python3.13 via uv)
set -eu
cd "$(dirname "$0")/.."
if [ ! -x "$HOME/.cargo/bin/cargo" ]; then
  curl --proto "=https" --tlsv1.2 -sSf https://sh.rustup.rs -o /tmp/rustup-init-grokbot.sh
  sh /tmp/rustup-init-grokbot.sh -y --profile minimal --component clippy,rustfmt --no-modify-path
fi
if [ ! -x tools/venv/bin/python3 ]; then
  /opt/homebrew/bin/uv venv tools/venv --python /opt/homebrew/bin/python3.13
  /opt/homebrew/bin/uv pip install --python tools/venv/bin/python3 pillow fonttools
fi
tools/venv/bin/python3 -c "import PIL, fontTools; print('PIL', PIL.__version__, 'fontTools', fontTools.version)"
