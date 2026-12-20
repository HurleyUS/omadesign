#!/bin/sh
# Build portable Linux tarballs on this machine. Never calls GitHub Actions.
# Links with Zig against glibc 2.35 so the binary runs on Asahi / Ubuntu 22.04+
# instead of demanding this Arch box's glibc 2.44.
set -eu
cd "$(dirname "$0")/.."
ROOT="$PWD"
VERSION="$(node scripts/version.mjs get)"
BUILD=1
ARCHITECTURES='aarch64 x86_64'
TARGET_ROOT="${CARGO_TARGET_DIR:-$ROOT/target}"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --package-only) BUILD=0; shift ;;
    --arch)
      case "${2:-}" in
        aarch64|x86_64) ARCHITECTURES="$2" ;;
        all) ARCHITECTURES='aarch64 x86_64' ;;
        *) echo 'use --arch aarch64|x86_64|all' >&2; exit 1 ;;
      esac
      shift 2
      ;;
    --target-dir)
      case "${2:-}" in /*) TARGET_ROOT="$2" ;; *) echo '--target-dir requires an absolute path' >&2; exit 1 ;; esac
      shift 2
      ;;
    *) echo 'usage: scripts/release.sh [--package-only] [--arch aarch64|x86_64|all] [--target-dir DIRECTORY]' >&2; exit 1 ;;
  esac
done
export CARGO_TARGET_DIR="$TARGET_ROOT"
case "$VERSION" in
  ''|*[!A-Za-z0-9.+-]*) echo "invalid package version: $VERSION" >&2; exit 1 ;;
esac
DIST="dist"
mkdir -p "$DIST"
for tool in node readelf tar sha256sum; do
  command -v "$tool" >/dev/null || { echo "missing release tool: $tool" >&2; exit 1; }
done
if [ "$BUILD" = 1 ]; then
  command -v cargo >/dev/null || { echo 'missing release tool: cargo' >&2; exit 1; }
fi

# Bundle a pinned runtime per architecture; do not depend on a system ORT.
for arch in $ARCHITECTURES; do
  sh scripts/prepare-ml-runtime.sh "$arch"
done
printf '%s  %s\n' 309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8 assets/models/u2netp.onnx | sha256sum -c
printf '%s  %s\n' 74b0bf4bdad2868e256ef722980586b7ff1a8b2c9ba0b8e526498cd28acf5b80 assets/models/realesr-general-x4v3.onnx | sha256sum -c

# LLVM LTO + zig cc's lld plugin is a fight we don't need.
export CARGO_PROFILE_RELEASE_LTO=false
export OMA_RAW_CXX_STDLIB=c++

if [ "$BUILD" = 1 ]; then
  chmod +x scripts/zig-cc scripts/zig-cc-aarch64 scripts/zig-cc-x86_64 \
    scripts/zig-cxx-aarch64 scripts/zig-cxx-x86_64 \
    scripts/zig-ar scripts/zig-ranlib
  for arch in $ARCHITECTURES; do
    echo "building $arch-unknown-linux-gnu (glibc 2.35)..."
    case "$arch" in
      aarch64)
        CC_aarch64_unknown_linux_gnu="$ROOT/scripts/zig-cc-aarch64" \
        CXX_aarch64_unknown_linux_gnu="$ROOT/scripts/zig-cxx-aarch64" \
        AR_aarch64_unknown_linux_gnu="$ROOT/scripts/zig-ar" \
        RANLIB_aarch64_unknown_linux_gnu="$ROOT/scripts/zig-ranlib" \
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER="$ROOT/scripts/zig-cc-aarch64" \
          cargo build --locked --release --bin omadesign --target aarch64-unknown-linux-gnu
        ;;
      x86_64)
        CC_x86_64_unknown_linux_gnu="$ROOT/scripts/zig-cc-x86_64" \
        CXX_x86_64_unknown_linux_gnu="$ROOT/scripts/zig-cxx-x86_64" \
        AR_x86_64_unknown_linux_gnu="$ROOT/scripts/zig-ar" \
        RANLIB_x86_64_unknown_linux_gnu="$ROOT/scripts/zig-ranlib" \
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER="$ROOT/scripts/zig-cc-x86_64" \
          cargo build --locked --release --bin omadesign --target x86_64-unknown-linux-gnu
        ;;
      *)
        echo "unsupported build architecture: $arch" >&2
        exit 1
        ;;
    esac
  done
fi

version_needs_names() {
  printf '%s\n' "$1" | awk '
    /^Version needs section '\''\.gnu\.version_r'\''/ { in_needs = 1; next }
    in_needs && (/^[[:space:]]*$/ || /^Version /) { in_needs = 0; next }
    in_needs && match($0, /Name:[[:space:]]+[^[:space:]]+/) {
      name = substr($0, RSTART, RLENGTH)
      sub(/^Name:[[:space:]]+/, "", name)
      print name
    }
  '
}

check_elf_arch() {
  label="$1"
  triple="$2"
  file="$3"
  case "$triple" in
    aarch64-*) expected_machine='AArch64' ;;
    x86_64-*) expected_machine='Advanced Micro Devices X86-64' ;;
    *) echo "refusing to ship $label: unsupported target triple: $triple" >&2; exit 1 ;;
  esac
  if ! elf_header="$(LC_ALL=C readelf -h "$file")"; then
    echo "could not inspect ELF header of $label" >&2
    exit 1
  fi
  if ! printf '%s\n' "$elf_header" | awk -v want_machine="$expected_machine" '
    /^[[:space:]]*Class:[[:space:]]+ELF64[[:space:]]*$/ { ok_class = 1 }
    /^[[:space:]]*Data:[[:space:]]+2'\''s complement, little endian[[:space:]]*$/ { ok_data = 1 }
    /^[[:space:]]*Machine:[[:space:]]+/ {
      line = $0
      sub(/^[[:space:]]*Machine:[[:space:]]+/, "", line)
      sub(/[[:space:]]+$/, "", line)
      if (line == want_machine) ok_machine = 1
    }
    END { exit !(ok_class && ok_data && ok_machine) }
  '; then
    echo "refusing to ship $label: ELF header does not match ELF64 little-endian $expected_machine" >&2
    printf '%s\n' "$elf_header" >&2
    exit 1
  fi
}

check_glibc_versions() {
  label="$1"
  versions_text="$2"
  needs_names="$(version_needs_names "$versions_text")"
  glibc_versions="$(printf '%s\n' "$needs_names" | grep '^GLIBC_' || true)"
  if [ -z "$glibc_versions" ]; then
    echo "refusing to ship $label: no required glibc versions found" >&2
    exit 1
  fi
  if ! printf '%s\n' "$glibc_versions" | awk -F '[_.]' '
    NF < 3 || $1 != "GLIBC" { exit 1 }
    { for (i = 2; i <= NF; i++) if ($i !~ /^[0-9]+$/) exit 1 }
    $2 > 2 || ($2 == 2 && $3 > 35) { exit 1 }
    $2 == 2 && $3 == 35 { for (i = 4; i <= NF; i++) if ($i > 0) exit 1 }
  '; then
    echo "refusing to ship $label: requires glibc newer than 2.35 or an unsupported ABI" >&2
    printf '%s\n' "$glibc_versions" >&2
    exit 1
  fi
}

resolve_strip_tool() {
  triple="$1"
  case "$triple" in
    aarch64-*) target_arch="aarch64"; strip_bin="aarch64-linux-gnu-strip" ;;
    x86_64-*) target_arch="x86_64"; strip_bin="x86_64-linux-gnu-strip" ;;
    *) echo "unsupported target triple for strip: $triple" >&2; exit 1 ;;
  esac
  if command -v "$strip_bin" >/dev/null 2>&1; then
    printf '%s\n' "$strip_bin"
    return 0
  fi
  if command -v llvm-strip >/dev/null 2>&1; then
    printf '%s\n' "llvm-strip"
    return 0
  fi
  if [ "$(uname -m)" = "$target_arch" ] && command -v strip >/dev/null 2>&1; then
    printf '%s\n' "strip"
    return 0
  fi
  echo "could not find strip tool for $triple; install $strip_bin or llvm-strip" >&2
  exit 1
}

package() {
  target_dir="$1"
  triple="$2"
  bin="$TARGET_ROOT/${target_dir}release/omadesign"
  if [ ! -x "$bin" ]; then
    echo "missing $bin" >&2
    exit 1
  fi
  case "$triple" in
    aarch64-*) loader_regex='ld-linux-aarch64\.so\.1'; ml_arch=aarch64 ;;
    x86_64-*) loader_regex='ld-linux-x86-64\.so\.2'; ml_arch=x64 ;;
    *) echo "unsupported target triple: $triple" >&2; exit 1 ;;
  esac
  name="omadesign-${VERSION}-${triple}"
  stage="${DIST}/${name}"
  rm -rf "$stage"
  mkdir -p "$stage"
  install -Dm755 "$bin" "$stage/omadesign"
  strip_tool="$(resolve_strip_tool "$triple")"
  "$strip_tool" "$stage/omadesign"

  # Inspect the stripped shipping executable. readelf understands both ELF
  # architectures on either build host; fail closed if inspection produces no evidence.
  check_elf_arch "$triple" "$triple" "$stage/omadesign"
  if ! versions="$(LC_ALL=C readelf --version-info "$stage/omadesign")"; then
    echo "could not inspect $stage/omadesign" >&2
    exit 1
  fi
  if ! native_libraries="$(LC_ALL=C readelf --dynamic "$stage/omadesign")"; then
    echo "could not inspect native dependencies of $stage/omadesign" >&2
    exit 1
  fi
  if printf '%s\n' "$native_libraries" | grep -Eq '\((RPATH|RUNPATH)\)'; then
    echo "refusing to ship $triple: binary contains unexpected RPATH/RUNPATH" >&2
    exit 1
  fi
  needed_libraries="$(printf '%s\n' "$native_libraries" | sed -n 's/.*(NEEDED)[[:space:]]*Shared library: \[\([^]]*\)\].*/\1/p')"
  if [ -z "$needed_libraries" ]; then
    echo "refusing to ship $triple: no DT_NEEDED entries found" >&2
    exit 1
  fi
  unexpected_libraries="$(printf '%s\n' "$needed_libraries" | grep -Ev "^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|${loader_regex})$" || true)"
  if [ -n "$unexpected_libraries" ]; then
    echo "refusing to ship $triple: unexpected external shared library dependency:" >&2
    printf '%s\n' "$unexpected_libraries" >&2
    exit 1
  fi
  bin_needs="$(version_needs_names "$versions")"
  if printf '%s\n' "$bin_needs" | grep -Eq '^(GLIBCXX|CXXABI|GCC)_'; then
    echo "refusing to ship $triple: unexpected C++/GCC runtime symbol version requirement" >&2
    exit 1
  fi
  check_glibc_versions "$triple" "$versions"
  max_glibc="$(printf '%s\n' "$glibc_versions" | LC_ALL=C sort -V | tail -1)"
  echo "$triple glibc ceiling: $max_glibc"
  install -Dm644 omadesign.desktop "$stage/omadesign.desktop"
  install -Dm644 assets/omadesign.svg "$stage/omadesign.svg"
  install -Dm644 omadesign-mime.xml "$stage/omadesign-mime.xml"
  # The archive has no source checkout; make its documentation links usable.
  sed "s|srcset=\"docs/|srcset=\"https://raw.githubusercontent.com/michaelmonetized/omadesign/v${VERSION}/docs/|g; s|src=\"docs/|src=\"https://raw.githubusercontent.com/michaelmonetized/omadesign/v${VERSION}/docs/|g; s|](docs/media/|](https://raw.githubusercontent.com/michaelmonetized/omadesign/v${VERSION}/docs/media/|g; s|](docs/|](https://github.com/michaelmonetized/omadesign/blob/v${VERSION}/docs/|g; s|](examples/|](https://github.com/michaelmonetized/omadesign/tree/v${VERSION}/examples/|g" \
    README.md > "$stage/README.md"
  chmod 644 "$stage/README.md"
  install -Dm644 LICENSE "$stage/LICENSE"
  runtime="$TARGET_ROOT/ml-downloads/onnxruntime-linux-$ml_arch-1.28.0"
  mkdir -p "$stage/lib" "$stage/licenses/ml" "$stage/licenses/rust"
  cp -P "$runtime/lib/"*.so* "$stage/lib/"
  cp vendor/ml-notices/* "$stage/licenses/ml/"
  cp vendor/rust-notices/* "$stage/licenses/rust/"
  # Inspect every shared object, not just the Rust executable.
  if [ ! -f "$stage/lib/libonnxruntime.so.1" ]; then
    echo "refusing to ship $triple: missing bundled lib/libonnxruntime.so.1" >&2
    exit 1
  fi
  inspected_libs=0
  for library in "$stage/lib/"*.so*; do
    if [ ! -e "$library" ] && [ ! -L "$library" ]; then
      continue
    fi
    if [ -L "$library" ]; then
      link_target="$(readlink "$library")"
      case "$link_target" in
        ''|*/*|..|.)
          echo "refusing to ship $library: non-sibling shared library symlink target ($link_target)" >&2
          exit 1
          ;;
      esac
      if [ ! -e "$stage/lib/$link_target" ] || [ ! -f "$library" ]; then
        echo "refusing to ship $library: broken shared library symlink ($link_target)" >&2
        exit 1
      fi
      continue
    fi
    if [ ! -f "$library" ]; then
      echo "refusing to ship $library: non-regular shared library entry" >&2
      exit 1
    fi
    inspected_libs=$((inspected_libs + 1))
    check_elf_arch "$library" "$triple" "$library"
    if ! lib_dynamic="$(LC_ALL=C readelf --dynamic "$library")"; then
      echo "could not inspect dynamic section of $library" >&2
      exit 1
    fi
    if printf '%s\n' "$lib_dynamic" | grep -Eq '\(RPATH\)'; then
      echo "refusing to ship $library: bundled shared library contains RPATH" >&2
      exit 1
    fi
    if ! printf '%s\n' "$lib_dynamic" | awk '
      /\(RUNPATH\)/ {
        total++
        if ($0 ~ /\(RUNPATH\)[[:space:]]+Library runpath: \[\$ORIGIN\][[:space:]]*$/) valid++
      }
      END { exit !(total == valid) }
    '; then
      echo "refusing to ship $library: bundled shared library contains unexpected RUNPATH" >&2
      printf '%s\n' "$lib_dynamic" | grep -E '\(RUNPATH\)' >&2 || true
      exit 1
    fi
    lib_needed="$(printf '%s\n' "$lib_dynamic" | sed -n 's/.*(NEEDED)[[:space:]]*Shared library: \[\([^]]*\)\].*/\1/p')"
    if [ -z "$lib_needed" ]; then
      echo "refusing to ship $library: no DT_NEEDED entries found" >&2
      exit 1
    fi
    unexpected_lib_needed="$(printf '%s\n' "$lib_needed" | grep -Ev "^(libc\.so\.6|libm\.so\.6|libdl\.so\.2|libpthread\.so\.0|librt\.so\.1|libstdc\+\+\.so\.6|libgcc_s\.so\.1|${loader_regex})$" || true)"
    if [ -n "$unexpected_lib_needed" ]; then
      echo "refusing to ship $library: unexpected bundled shared library DT_NEEDED dependency:" >&2
      printf '%s\n' "$unexpected_lib_needed" >&2
      exit 1
    fi
    if ! lib_versions="$(LC_ALL=C readelf --version-info "$library")"; then
      echo "could not inspect $library" >&2
      exit 1
    fi
    check_glibc_versions "$library" "$lib_versions"
    lib_needs="$(version_needs_names "$lib_versions")"
    glibcxx_versions="$(printf '%s\n' "$lib_needs" | grep '^GLIBCXX_' || true)"
    if [ -n "$glibcxx_versions" ] && ! printf '%s\n' "$glibcxx_versions" | awk -F '[_.]' '
      NF < 3 || $1 != "GLIBCXX" { exit 1 }
      { for (i = 2; i <= NF; i++) if ($i !~ /^[0-9]+$/) exit 1 }
      $2 > 3 || ($2 == 3 && $3 > 4) || ($2 == 3 && $3 == 4 && ($4 + 0) > 30) { exit 1 }
      $2 == 3 && $3 == 4 && ($4 + 0) == 30 { for (i = 5; i <= NF; i++) if ($i > 0) exit 1 }
    '; then
      echo "refusing to ship $library: requires GLIBCXX newer than Ubuntu 22.04 (3.4.30)" >&2
      printf '%s\n' "$glibcxx_versions" >&2
      exit 1
    fi
    cxxabi_versions="$(printf '%s\n' "$lib_needs" | grep '^CXXABI_' || true)"
    if [ -n "$cxxabi_versions" ] && ! printf '%s\n' "$cxxabi_versions" | awk -F '[_.]' '
      NF < 3 || $1 != "CXXABI" { exit 1 }
      { for (i = 2; i <= NF; i++) if ($i !~ /^[0-9]+$/) exit 1 }
      $2 > 1 || ($2 == 1 && $3 > 3) || ($2 == 1 && $3 == 3 && ($4 + 0) > 13) { exit 1 }
      $2 == 1 && $3 == 3 && ($4 + 0) == 13 { for (i = 5; i <= NF; i++) if ($i > 0) exit 1 }
    '; then
      echo "refusing to ship $library: requires CXXABI newer than Ubuntu 22.04 (1.3.13)" >&2
      printf '%s\n' "$cxxabi_versions" >&2
      exit 1
    fi
  done
  if [ "$inspected_libs" -eq 0 ]; then
    echo "refusing to ship $triple: no bundled regular shared libraries inspected in $stage/lib" >&2
    exit 1
  fi
  install -Dm644 skills/omadesign-create/SKILL.md "$stage/skills/omadesign-create/SKILL.md"
  mkdir -p "$stage/docs"
  for document in MANUAL.md layout.md format-support.md cloud.md plugins.md brushes.md CONTRIBUTING.md; do
    install -Dm644 "docs/$document" "$stage/docs/$document"
  done
  install -Dm644 site/public/llms.txt "$stage/docs/llms.txt"
  install -Dm644 assets/phosphor/LICENSE-MIT "$stage/LICENSE-Phosphor"
  mkdir -p "$stage/licenses/libraw" "$stage/licenses/native-notices"
  cp vendor/libraw/* "$stage/licenses/libraw/"
  cp vendor/native-notices/* "$stage/licenses/native-notices/"
  cp docs/licenses/effectcraft-model-MIT.txt "$stage/licenses/native-notices/EffectCraft-MIT.txt"
  mkdir -p "$stage/licenses/lua" "$stage/plugins"
  cp vendor/lua-notices/* "$stage/licenses/lua/"
  cp -R plugins/studio-starter "$stage/plugins/"
  install -Dm755 scripts/install.sh "$stage/install.sh"
  tar -C "$DIST" -czf "${DIST}/${name}.tar.gz" "$name"
  (cd "$DIST" && sha256sum "${name}.tar.gz" > "${name}.tar.gz.sha256" && sha256sum -c "${name}.tar.gz.sha256")
  echo "wrote ${DIST}/${name}.tar.gz"
}

for arch in $ARCHITECTURES; do
  package "$arch-unknown-linux-gnu/" "$arch-unknown-linux-gnu"
done
sh scripts/package-installer.sh "$VERSION" "$ARCHITECTURES"

echo
ls -lh "$DIST"/*.tar.gz
cat "$DIST"/*.sha256

# Preview what scripts/oma-cleanup.sh would reclaim; nothing is deleted here.
echo
echo "Cleanup preview (run scripts/oma-cleanup.sh --apply to delete):"
bash scripts/oma-cleanup.sh || echo "cleanup preview failed (release output is unaffected)"
