#!/bin/sh
# ssmr installer for macOS and Linux.
#   curl -fsSL https://raw.githubusercontent.com/zgcasas/ssmr/main/install.sh | sh
# Env vars: SSMR_VERSION (e.g. v1.0.0, default latest), SSMR_INSTALL_DIR.
set -eu

REPO="zgcasas/ssmr"
VERSION="${SSMR_VERSION:-latest}"

os=$(uname -s)
arch=$(uname -m)
case "$os" in
  Linux)  os_part="unknown-linux-musl" ;;
  Darwin) os_part="apple-darwin" ;;
  *) echo "Unsupported OS: $os (on Windows use install.ps1)" >&2; exit 1 ;;
esac
case "$arch" in
  x86_64|amd64)  arch_part="x86_64" ;;
  arm64|aarch64) arch_part="aarch64" ;;
  *) echo "Unsupported architecture: $arch" >&2; exit 1 ;;
esac
target="${arch_part}-${os_part}"
asset="ssmr-${target}.tar.gz"

if [ "$VERSION" = "latest" ]; then
  url="https://github.com/${REPO}/releases/latest/download/${asset}"
else
  url="https://github.com/${REPO}/releases/download/${VERSION}/${asset}"
fi

if [ -n "${SSMR_INSTALL_DIR:-}" ]; then
  dir="$SSMR_INSTALL_DIR"
elif [ -w /usr/local/bin ]; then
  dir="/usr/local/bin"
else
  dir="$HOME/.local/bin"
fi
mkdir -p "$dir"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

echo "Downloading $url"
if command -v curl >/dev/null 2>&1; then
  curl -fsSL "$url" -o "$tmp/$asset"
else
  wget -qO "$tmp/$asset" "$url"
fi
tar -xzf "$tmp/$asset" -C "$tmp"
install -m 755 "$tmp/ssmr" "$dir/ssmr" 2>/dev/null || { cp "$tmp/ssmr" "$dir/ssmr"; chmod 755 "$dir/ssmr"; }

echo "Installed ssmr to $dir/ssmr"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) echo "Note: $dir is not on your PATH. Add it with:  export PATH=\"$dir:\$PATH\"" ;;
esac
"$dir/ssmr" --version
