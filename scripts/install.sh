#!/bin/sh
# Install the pushee CLI.
#
#   curl -fsSL https://raw.githubusercontent.com/pusheedotio/pushee-cli/main/scripts/install.sh | sh
#
#   (on macOS, prefer: brew install pusheedotio/tap/pushee)
#
# PUSHEE_VERSION=2.0.0      install that version instead of the latest
# PUSHEE_INSTALL_DIR=/path  install there instead of /usr/local/bin or ~/.local/bin
set -eu

REPO="${PUSHEE_CLI_REPO:-pusheedotio/pushee-cli}"

say() { printf '%s\n' "$*" >&2; }
die() { say "error: $*"; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is required"; }

fetch() { # url dest
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$2" "$1"
  else
    die "curl or wget is required"
  fi
}

case "$(uname -s)" in
  Darwin) os=apple-darwin ;;
  Linux) os=unknown-linux-gnu ;;
  *) die "unsupported OS $(uname -s); download a release from https://github.com/$REPO/releases" ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) die "unsupported architecture $(uname -m)" ;;
esac
target="$arch-$os"

need tar

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT INT TERM

version="${PUSHEE_VERSION:-}"
version="${version#v}"
if [ -n "$version" ]; then
  base="https://github.com/$REPO/releases/download/v$version"
else
  base="https://github.com/$REPO/releases/latest/download"
fi

archive="pushee-$target.tar.gz"
say "Downloading pushee ${version:-(latest)} ($target)"
fetch "$base/$archive" "$tmp/$archive" || die "download failed: $base/$archive"
fetch "$base/$archive.sha256" "$tmp/$archive.sha256" || die "download failed: $archive.sha256"

want="$(awk '{ print $1 }' "$tmp/$archive.sha256")"
[ -n "$want" ] || die "empty checksum file for $archive"
if command -v sha256sum >/dev/null 2>&1; then
  got="$(sha256sum "$tmp/$archive" | awk '{print $1}')"
elif command -v shasum >/dev/null 2>&1; then
  got="$(shasum -a 256 "$tmp/$archive" | awk '{print $1}')"
else
  die "sha256sum or shasum is required"
fi
[ "$got" = "$want" ] || die "checksum mismatch for $archive"

mkdir "$tmp/x"
tar -xzf "$tmp/$archive" -C "$tmp/x"
bin="$(find "$tmp/x" -type f -name pushee | head -n 1)"
[ -n "$bin" ] || die "$archive does not contain pushee"
mv "$bin" "$tmp/pushee"

dir="${PUSHEE_INSTALL_DIR:-}"
if [ -z "$dir" ]; then
  if [ -w /usr/local/bin ]; then
    dir=/usr/local/bin
  else
    dir="$HOME/.local/bin"
  fi
fi
mkdir -p "$dir"
install -m 0755 "$tmp/pushee" "$dir/pushee" 2>/dev/null || {
  cp "$tmp/pushee" "$dir/pushee" && chmod 0755 "$dir/pushee"
} || die "cannot write to $dir (set PUSHEE_INSTALL_DIR or run with sudo)"

say "Installed $dir/pushee"
case ":$PATH:" in
  *":$dir:"*) ;;
  *) say "Add $dir to your PATH to run pushee." ;;
esac
"$dir/pushee" version >&2 || true
