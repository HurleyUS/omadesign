#!/bin/sh
# Pinned CPU runtime, fetched only by the builder. The installed app never fetches it.
set -eu
cd "$(dirname "$0")/.."
arch="${1:-$(uname -m)}"
case "$arch" in
  aarch64|aarch64-unknown-linux-gnu) arch=aarch64; sha=e15ff8b5d85afe6c144d97c6fd432254bf76a219daaf17658087d6ecb3e8f0bb ;;
  x86_64|x86_64-unknown-linux-gnu) arch=x64; sha=a3e1b79d7bb1bf09696ce675f49e4064e6c81f6202b8225624fff0e93f8d6407 ;;
  *) echo "Unsupported ONNX Runtime architecture: $arch" >&2; exit 1 ;;
esac
name="onnxruntime-linux-$arch-1.28.0"
cache="${CARGO_TARGET_DIR:-target}/ml-downloads"
if [ -L "$cache" ]; then
  echo "Refusing symlinked ML runtime cache directory: $cache" >&2
  exit 1
fi
mkdir -p -- "$cache"
archive="$cache/$name.tgz"
if [ -L "$archive" ]; then
  echo "Refusing symlinked ML runtime archive: $archive" >&2
  exit 1
fi
part=""
extract_tmp=""
cleanup() {
  if [ -n "$part" ]; then
    rm -f -- "$part"
  fi
  if [ -n "$extract_tmp" ]; then
    rm -rf -- "$extract_tmp"
  fi
}
trap cleanup EXIT HUP INT TERM
if ! printf '%s  %s\n' "$sha" "$archive" | sha256sum -c --status 2>/dev/null; then
  part="$(mktemp "$cache/.runtime.XXXXXX")"
  curl --proto '=https' --tlsv1.2 --fail --location --retry 3 --output "$part" \
    "https://github.com/microsoft/onnxruntime/releases/download/v1.28.0/$name.tgz"
  printf '%s  %s\n' "$sha" "$part" | sha256sum -c >&2
  mv -- "$part" "$archive"
  part=""
fi
# Always extract the verified archive cleanly into a fresh staging directory,
# including upstream license and notices, then atomically replace $cache/$name.
extract_tmp="$(mktemp -d "$cache/.extract.XXXXXX")"
tar --no-same-owner --no-same-permissions -xzf "$archive" -C "$extract_tmp"
if [ ! -d "$extract_tmp/$name" ] || [ -L "$extract_tmp/$name" ]; then
  echo "Unexpected ONNX Runtime archive layout: missing directory $name" >&2
  exit 1
fi
rm -rf -- "$cache/$name"
mv -- "$extract_tmp/$name" "$cache/$name"
rm -rf -- "$extract_tmp"
extract_tmp=""
printf '%s\n' "$cache/$name"
