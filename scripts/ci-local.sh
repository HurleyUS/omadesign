#!/usr/bin/env bash
# Local CI verification suite for Omadesign (HurleyUS/omadesign).
# Designed for hpeliteclient (5.7 GB RAM / zram) and fleet-ci/run-ci.sh (R2 fail-closed).
#
# Recommended invocation (handles flock, RAM/swap guard, cgroup, logging):
#   ~/Projects/fleet-ci/run-ci.sh --script ~/Projects/omadesign/scripts/ci-local.sh ~/Projects/omadesign
#   (Pass --no-pull when testing an uncommitted tree or local-only branch; pass
#   --build-timeout 1800 on cold/large-rebuild runs.)
#
# Standalone invocation should serialize heavy builds with:
#   flock -o -w 600 /tmp/fleet-ci-heavy.lock nice -n 10 bash scripts/ci-local.sh
set -euo pipefail

unset CDPATH BASH_ENV ENV \
  PYTHONPATH PYTHONSTARTUP PYTHONUSERBASE PYTHONINSPECT PYTHONHOME
for _ci_var in "${!GIT_@}" "${!GITLEAKS_@}"; do
  unset "$_ci_var"
done
unset _ci_var

export PYTHONDONTWRITEBYTECODE=1

usage() {
  cat <<'USAGE'
Usage: scripts/ci-local.sh [options]

Run Omadesign's deterministic, OOM-safe, R2 fail-closed local CI verification suite.

Options:
  --strict           Require optional tools (inkscape, rsvg-convert),
                     pass `-D warnings` to cargo clippy, and forbid --skip-gitleaks
  --skip-gitleaks    Skip the gitleaks secret scan stage (forbidden in strict mode
                     or when FLEET_CI_REQUIRE_GITLEAKS=1)
  --frozen           Pass `--frozen` (`--locked --offline`) to Cargo
  -h, --help         Show this help and exit

Environment overrides (FLEET_CI_* pass through fleet-ci/run-ci.sh):
  FLEET_CI_REPO_DIR              Override target repository root (non-symlink)
  FLEET_CI_STRICT=1              Equivalent to --strict (0|1)
  FLEET_CI_REQUIRE_INKSCAPE=1    Fail if inkscape/rsvg-convert is absent (0|1)
  OMADESIGN_CI_REQUIRE_INKSCAPE=1 Alias for FLEET_CI_REQUIRE_INKSCAPE=1 (0|1)
  FLEET_CI_SKIP_GITLEAKS=1       Equivalent to --skip-gitleaks (0|1; forbidden in strict mode)
  FLEET_CI_REQUIRE_GITLEAKS=1    Forbid skipping gitleaks even outside --strict (0|1)
  FLEET_CI_CLIPPY_DENY_WARNINGS=1 Pass `-D warnings` to cargo clippy (0|1)
  FLEET_CI_CARGO_OFFLINE=1       Equivalent to --frozen (0|1)
  CARGO_BUILD_JOBS               Parallel Cargo jobs (default: 2 if >=2560MB avail, else 1)
  RUST_TEST_THREADS              Parallel test threads per binary (default: 2)
  RAYON_NUM_THREADS              Rayon worker threads during tests (default: 2)
USAGE
}

die() {
  printf 'ERROR [ci-local]: %s\n' "$*" >&2
  exit 1
}

die_usage() {
  printf 'ERROR [ci-local]: %s\n' "$*" >&2
  exit 2
}

warn() {
  printf 'WARN [ci-local]: %s\n' "$*" >&2
}

parse_bool_env() {
  local name="$1" raw="${2:-}" out_var="$3"
  case "$raw" in
    ""|0) printf -v "$out_var" '%s' "0" ;;
    1) printf -v "$out_var" '%s' "1" ;;
    *) die "$name must be 0 or 1 (got '$raw')" ;;
  esac
}

require_pos_int() {
  local name="$1" val="$2"
  [[ "$val" =~ ^[1-9][0-9]*$ ]] || die "$name must be a positive integer (got '$val')"
}

bootstrap_path() {
  local new_path="" entry home_clean="${HOME:-}"
  while [[ "$home_clean" != "/" && "$home_clean" == */ ]]; do
    home_clean="${home_clean%/}"
  done
  local -a preferred=()
  if [[ -n "$home_clean" && "$home_clean" != "/" && ! -L "$home_clean" && -d "$home_clean" ]]; then
    preferred=(
      "$home_clean/.local/bin"
      "$home_clean/.vite-plus/bin"
      "$home_clean/.bun/bin"
      "$home_clean/.cargo/bin"
      "$home_clean/.local/share/pnpm"
      "$home_clean/.local/share/mise/shims"
    )
  fi
  if (( ${#preferred[@]} > 0 )); then
    for entry in "${preferred[@]}"; do
      if [[ -d "$entry" ]]; then
        case ":${new_path}:" in
          *":$entry:"*) ;;
          *) new_path="${new_path:+$new_path:}$entry" ;;
        esac
      fi
    done
  fi
  local -a old_entries=()
  IFS=':' read -r -a old_entries <<< "${PATH:-}"
  for entry in "${old_entries[@]}"; do
    [[ -n "$entry" ]] || continue
    case ":${new_path}:" in
      *":$entry:"*) ;;
      *) new_path="${new_path:+$new_path:}$entry" ;;
    esac
  done
  export PATH="$new_path"
}

mem_avail_mb() {
  if [[ -r /proc/meminfo ]]; then
    awk '/^MemAvailable:/ { printf "%d\n", int($2 / 1024); found=1; exit } END { if (!found) print 0 }' /proc/meminfo
  else
    printf '0\n'
  fi
}

# Parse CLI args before validating ambient env vars so --help always exits 0.
CLI_STRICT=0
CLI_SKIP_GITLEAKS=0
CLI_FROZEN=0
while (( $# > 0 )); do
  case "$1" in
    --strict) CLI_STRICT=1; shift ;;
    --skip-gitleaks) CLI_SKIP_GITLEAKS=1; shift ;;
    --frozen) CLI_FROZEN=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die_usage "Unknown option: $1 (use --help for usage)" ;;
  esac
done

env_strict=0
env_skip_gitleaks=0
env_require_gitleaks=0
env_require_inkscape=0
env_oma_require_inkscape=0
env_clippy_deny_warnings=0
env_cargo_offline=0
env_temp_clone=0

parse_bool_env "FLEET_CI_STRICT" "${FLEET_CI_STRICT:-}" env_strict
parse_bool_env "FLEET_CI_SKIP_GITLEAKS" "${FLEET_CI_SKIP_GITLEAKS:-}" env_skip_gitleaks
parse_bool_env "FLEET_CI_REQUIRE_GITLEAKS" "${FLEET_CI_REQUIRE_GITLEAKS:-}" env_require_gitleaks
parse_bool_env "FLEET_CI_REQUIRE_INKSCAPE" "${FLEET_CI_REQUIRE_INKSCAPE:-}" env_require_inkscape
parse_bool_env "OMADESIGN_CI_REQUIRE_INKSCAPE" "${OMADESIGN_CI_REQUIRE_INKSCAPE:-}" env_oma_require_inkscape
parse_bool_env "FLEET_CI_CLIPPY_DENY_WARNINGS" "${FLEET_CI_CLIPPY_DENY_WARNINGS:-}" env_clippy_deny_warnings
parse_bool_env "FLEET_CI_CARGO_OFFLINE" "${FLEET_CI_CARGO_OFFLINE:-}" env_cargo_offline
parse_bool_env "FLEET_CI_TEMP_CLONE" "${FLEET_CI_TEMP_CLONE:-}" env_temp_clone

STRICT=0
SKIP_GITLEAKS=0
REQUIRE_GITLEAKS=0
REQUIRE_INKSCAPE=0
CLIPPY_DENY_WARNINGS=0
CARGO_OFFLINE=0

if (( CLI_STRICT == 1 || env_strict == 1 )); then STRICT=1; fi
if (( CLI_SKIP_GITLEAKS == 1 || env_skip_gitleaks == 1 )); then SKIP_GITLEAKS=1; fi
if (( STRICT == 1 || env_require_gitleaks == 1 )); then REQUIRE_GITLEAKS=1; fi
if (( STRICT == 1 || env_require_inkscape == 1 || env_oma_require_inkscape == 1 )); then REQUIRE_INKSCAPE=1; fi
if (( STRICT == 1 || env_clippy_deny_warnings == 1 )); then CLIPPY_DENY_WARNINGS=1; fi
if (( CLI_FROZEN == 1 || env_cargo_offline == 1 )); then CARGO_OFFLINE=1; fi

if (( SKIP_GITLEAKS == 1 && (STRICT == 1 || REQUIRE_GITLEAKS == 1) )); then
  die "Refusing --skip-gitleaks / FLEET_CI_SKIP_GITLEAKS=1 when strict mode (--strict / FLEET_CI_STRICT=1) or FLEET_CI_REQUIRE_GITLEAKS=1 is active"
fi

# Unified cleanup traps initialized before creating any temporary directories.
CI_TMPDIR=""
CI_WORK=""
CLEANUP_DONE=0
safe_rm_dir() {
  local d="$1"
  if [[ -n "$d" && "$d" == /* && "$d" != "/" && ! -L "$d" && -d "$d" ]]; then
    find "$d" -type d ! -perm -u+rwx -exec chmod u+rwx -- {} \; 2>/dev/null || true
    rm -rf -- "$d"
  fi
}
cleanup() {
  local rc=$?
  if (( CLEANUP_DONE == 1 )); then
    return "$rc"
  fi
  CLEANUP_DONE=1
  set +e
  safe_rm_dir "${CI_WORK:-}"
  safe_rm_dir "${CI_TMPDIR:-}"
  return "$rc"
}
on_signal() {
  local sig_rc="$1"
  trap - INT TERM HUP
  cleanup
  exit "$sig_rc"
}
trap cleanup EXIT
trap 'on_signal 130' INT
trap 'on_signal 143' TERM
trap 'on_signal 129' HUP

bootstrap_path

command -v python3 >/dev/null 2>&1 || die "Required tool not found on PATH: python3"

# Validate paths via Python (trailing-slash & ancestor-symlink safe).
# mode=absdir: require absolute, non-'/', no '..', non-symlink existing dir, canonical != '/'.
# mode=tmpdir: require absolute, non-'/', no '..', zero symlink components anywhere, existing dir.
# mode=dir:    require non-empty, non-'/', target non-symlink existing dir, canonical != '/'.
validate_dir_py() {
  local mode="$1" raw="$2" label="$3"
  python3 -I -B - "$mode" "$raw" "$label" <<'PY'
import os
import stat
import sys

mode, raw, label = sys.argv[1], sys.argv[2], sys.argv[3]
if not raw:
    sys.stderr.write(f"ERROR [ci-local]: {label} is empty\n")
    sys.exit(1)
if "\n" in raw or "\r" in raw:
    sys.stderr.write(f"ERROR [ci-local]: refusing newline in {label}\n")
    sys.exit(1)

trimmed = raw.rstrip("/") or "/"
if trimmed == "/":
    sys.stderr.write(f"ERROR [ci-local]: refusing root directory as {label}\n")
    sys.exit(1)

if mode == "tmpdir":
    if not os.path.isabs(trimmed):
        sys.stderr.write(f"ERROR [ci-local]: {label} must be an absolute path: {raw}\n")
        sys.exit(1)
    parts = [p for p in trimmed.split("/") if p]
    if ".." in parts:
        sys.stderr.write(f"ERROR [ci-local]: refusing '..' component in {label}: {raw}\n")
        sys.exit(1)
    cur = ""
    st = None
    for part in parts:
        cur = f"{cur}/{part}"
        try:
            st = os.lstat(cur)
        except OSError as exc:
            sys.stderr.write(f"ERROR [ci-local]: {label} path inaccessible ({cur}): {exc}\n")
            sys.exit(1)
        if stat.S_ISLNK(st.st_mode):
            sys.stderr.write(f"ERROR [ci-local]: refusing symlinked {label} or symlink component: {raw} ({cur})\n")
            sys.exit(1)
    if st is None or not stat.S_ISDIR(st.st_mode):
        sys.stderr.write(f"ERROR [ci-local]: {label} is not a directory: {raw}\n")
        sys.exit(1)
    canon = os.path.realpath(trimmed, strict=True)
    norm = os.path.normpath(trimmed)
    if canon != norm or canon == "/":
        sys.stderr.write(f"ERROR [ci-local]: refusing {label} resolving through symlink or root: {raw} -> {canon}\n")
        sys.exit(1)
    sys.stdout.write(canon)
elif mode in ("absdir", "dir"):
    if mode == "absdir":
        if not os.path.isabs(trimmed):
            sys.stderr.write(f"ERROR [ci-local]: {label} must be an absolute path: {raw}\n")
            sys.exit(1)
        if ".." in [p for p in trimmed.split("/") if p]:
            sys.stderr.write(f"ERROR [ci-local]: refusing '..' component in {label}: {raw}\n")
            sys.exit(1)
    try:
        st = os.lstat(trimmed)
    except OSError as exc:
        sys.stderr.write(f"ERROR [ci-local]: {label} does not exist: {raw} ({exc})\n")
        sys.exit(1)
    if stat.S_ISLNK(st.st_mode):
        sys.stderr.write(f"ERROR [ci-local]: refusing symlink {label}: {raw}\n")
        sys.exit(1)
    if not stat.S_ISDIR(st.st_mode):
        sys.stderr.write(f"ERROR [ci-local]: {label} is not a directory: {raw}\n")
        sys.exit(1)
    canon = os.path.realpath(trimmed, strict=True)
    if canon == "/":
        sys.stderr.write(f"ERROR [ci-local]: refusing root directory as {label}\n")
        sys.exit(1)
    sys.stdout.write(canon)
else:
    sys.stderr.write(f"ERROR [ci-local]: unknown validation mode: {mode}\n")
    sys.exit(1)
PY
}

CANON_HOME="$(validate_dir_py absdir "${HOME:-}" "HOME")"

SCRIPT_SOURCE="${BASH_SOURCE[0]}"
[[ -f "$SCRIPT_SOURCE" && ! -L "$SCRIPT_SOURCE" ]] || die "Refusing missing or symlinked script path: $SCRIPT_SOURCE"
SCRIPT_PARENT="$(dirname -- "$SCRIPT_SOURCE")"
SCRIPT_DIR="$(validate_dir_py dir "$SCRIPT_PARENT" "script directory")"
SCRIPT_REPO_DIR="$(validate_dir_py dir "$SCRIPT_DIR/.." "script repository directory")"

if [[ -n "${FLEET_CI_REPO_DIR:-}" ]]; then
  REPO_DIR="$(validate_dir_py dir "$FLEET_CI_REPO_DIR" "FLEET_CI_REPO_DIR")"
else
  REPO_DIR="$SCRIPT_REPO_DIR"
fi

# Ensure disk-backed TMPDIR strictly inside canonical $HOME (avoid RAM-backed /tmp
# tmpfs and satisfy tests asserting paths under /home) and outside $REPO_DIR.
# Any explicit invalid/symlinked caller TMPDIR fails closed immediately.
use_caller_tmp=0
if [[ -n "${TMPDIR:-}" ]]; then
  tmp_canon="$(validate_dir_py tmpdir "$TMPDIR" "TMPDIR")"
  if [[ "$tmp_canon" == "$REPO_DIR" || "$tmp_canon" == "$REPO_DIR/"* ]]; then
    die "Refusing TMPDIR inside repository directory: $tmp_canon (repo: $REPO_DIR)"
  fi
  if [[ "$tmp_canon" == "$CANON_HOME/"* ]]; then
    export TMPDIR="$tmp_canon"
    use_caller_tmp=1
  fi
fi
if (( use_caller_tmp == 0 )); then
  cache_dir="$CANON_HOME/.cache"
  if [[ "$cache_dir" == "$REPO_DIR" || "$cache_dir" == "$REPO_DIR/"* ]]; then
    die "Refusing cache directory inside repository directory: $cache_dir"
  fi
  [[ ! -L "$cache_dir" ]] || die "Refusing symlinked cache directory: $cache_dir"
  if [[ -e "$cache_dir" && ! -d "$cache_dir" ]]; then
    die "Cache path exists and is not a directory: $cache_dir"
  fi
  mkdir -p -- "$cache_dir"
  [[ -d "$cache_dir" && ! -L "$cache_dir" ]] || die "Cache path is not a regular directory: $cache_dir"
  old_umask="$(umask)"
  umask 077
  CI_TMPDIR="$(mktemp -d -- "$cache_dir/omadesign-ci-tmp.XXXXXX")"
  umask "$old_umask"
  [[ -d "$CI_TMPDIR" && ! -L "$CI_TMPDIR" ]] || die "Failed to create private temporary directory"
  export TMPDIR="$CI_TMPDIR"
fi
if [[ "$TMPDIR" == "$REPO_DIR" || "$TMPDIR" == "$REPO_DIR/"* ]]; then
  die "Refusing TMPDIR inside repository directory: $TMPDIR (repo: $REPO_DIR)"
fi
export TMP="$TMPDIR"
export TEMP="$TMPDIR"

old_umask="$(umask)"
umask 077
CI_WORK="$(mktemp -d -- "$TMPDIR/omadesign-ci-work.XXXXXX")"
mkdir -p -m 700 -- "$CI_WORK/tmp" "$CI_WORK/wt-scan"
EMPTY_IGNORE="$CI_WORK/empty.gitleaksignore"
: > "$EMPTY_IGNORE"
chmod 600 -- "$EMPTY_IGNORE"
umask "$old_umask"

cd -- "$REPO_DIR"
[[ -f Cargo.toml && ! -L Cargo.toml ]] || die "Cargo.toml missing or symlink in $REPO_DIR"

if [[ -L "$REPO_DIR/.test-scratch" ]]; then
  die "Refusing symlinked .test-scratch directory: $REPO_DIR/.test-scratch"
fi
if [[ -e "$REPO_DIR/.test-scratch" && ! -d "$REPO_DIR/.test-scratch" ]]; then
  die ".test-scratch exists and is not a directory: $REPO_DIR/.test-scratch"
fi
mkdir -p -- "$REPO_DIR/.test-scratch"

stages_run=0
run_stage() {
  local label="$1"
  shift
  local start_s="$SECONDS"
  printf '\n=== [ci-local] %s ===\n' "$label"
  "$@"
  local elapsed=$((SECONDS - start_s))
  stages_run=$((stages_run + 1))
  printf -- '--- [ci-local] %s OK (%ds) ---\n' "$label" "$elapsed"
}

IN_GIT_REPO=0
detect_git_repo() {
  IN_GIT_REPO=0
  if [[ -e "$REPO_DIR/.git" || -L "$REPO_DIR/.git" ]]; then
    [[ ! -L "$REPO_DIR/.git" ]] || die "Refusing symlinked .git in repository root: $REPO_DIR/.git"
    [[ -d "$REPO_DIR/.git" || -f "$REPO_DIR/.git" ]] || die "Refusing non-regular/non-directory .git in repository root: $REPO_DIR/.git"
    command -v git >/dev/null 2>&1 || die "Repository contains .git but git is not found on PATH"
    local git_top canon_top
    git_top="$(git rev-parse --show-toplevel)" || die "Failed to inspect git repository at $REPO_DIR"
    canon_top="$(validate_dir_py dir "$git_top" "git toplevel")"
    [[ "$canon_top" == "$REPO_DIR" ]] || die "git toplevel ($canon_top) does not match repository root ($REPO_DIR)"
    IN_GIT_REPO=1
  fi
}

check_no_gitleaks_overrides() {
  local p
  for p in .gitleaks.toml .gitleaksignore; do
    if [[ -e "$p" || -L "$p" ]]; then
      die "Refusing unexpected gitleaks override file in repository root: $p"
    fi
  done

  local nested_file="$CI_WORK/gitleaks-overrides.nul"
  find . \
    \( -type d \( \
      -name '.git' -o -name 'node_modules' -o -name '.next' -o -name '.turbo' -o -name '.venv' \
      -o -path './target' -o -path './dist' -o -path './.artifacts' -o -path './artifacts' \
      -o -path './.worktrees' -o -path './.qa-runs' -o -path './.test-scratch' -o -path './.cache' \
      -o -path './.vite' -o -path './.tmp-brush' -o -path './.t' -o -path './profiles' \
      -o -path './.fallow' -o -path './.vercel' -o -path './.convex' \
      -o -path './remotion/out' -o -path './site/dist' -o -path './site/.output' \
      -o -path './site/.vercel' -o -path './site/.vinxi' -o -path './site/.nitro' \
      -o -path './site/.wrangler' -o -path './site/.pages' -o -path './site/.pages-build' \
    \) -prune \) \
    -o \( -name '.gitleaks.toml' -o -name '.gitleaksignore' \) -print0 > "$nested_file"
  if [[ -s "$nested_file" ]]; then
    printf 'ERROR [ci-local]: Unexpected gitleaks override file in repository:\n' >&2
    tr '\0' '\n' < "$nested_file" >&2
    return 1
  fi

  # Also reject any git-tracked override file, even if located under a pruned directory.
  if [[ -e "$REPO_DIR/.git" && ! -L "$REPO_DIR/.git" && ( -d "$REPO_DIR/.git" || -f "$REPO_DIR/.git" ) ]] \
    && command -v git >/dev/null 2>&1; then
    local git_top canon_top
    if git_top="$(git rev-parse --show-toplevel 2>/dev/null)" \
      && canon_top="$(validate_dir_py dir "$git_top" "git toplevel" 2>/dev/null)" \
      && [[ "$canon_top" == "$REPO_DIR" ]]; then
      python3 -I -B - <<'PY'
import subprocess
import sys

proc = subprocess.run(["git", "ls-files", "-z"], capture_output=True, check=True)
bad = []
for raw in proc.stdout.split(b"\0"):
    if not raw:
        continue
    rel = raw.decode("utf-8", errors="replace")
    parts = rel.split("/")
    if any(p in (".gitleaks.toml", ".gitleaksignore") for p in parts):
        bad.append(rel)
if bad:
    sys.stderr.write("ERROR [ci-local]: Unexpected tracked gitleaks override file in git index:\n")
    for item in bad:
        sys.stderr.write(f"  {item}\n")
    sys.exit(1)
PY
    fi
  fi

  printf 'No gitleaks override files found.\n'
}

# Stage working-tree or non-git files into $CI_WORK/wt-scan using strict dir_fd
# + O_NOFOLLOW traversal on BOTH source and destination, rejecting '..'
# traversal, absolute paths, symlink escapes, non-regular files, and inode swaps.
copy_for_scan_batch() {
  local mode="$1"
  local tracked_list="$2"
  local untracked_list="$3"
  python3 -I -B - "$mode" "$REPO_DIR" "$CI_WORK/wt-scan" "$tracked_list" "$untracked_list" <<'PY'
import hashlib
import os
import shutil
import stat
import sys

mode, repo_dir, scan_dir, tracked_path, untracked_path = sys.argv[1:6]
repo_prefix = repo_dir + os.sep

heavy_top_dirs = {
    "target",
    "dist",
    ".artifacts",
    "artifacts",
    ".worktrees",
    ".qa-runs",
    ".test-scratch",
    ".cache",
    ".vite",
    ".tmp-brush",
    ".t",
    "profiles",
    ".fallow",
    ".vercel",
    ".convex",
}
heavy_two_level_dirs = {
    ("remotion", "out"),
    ("remotion", "node_modules"),
    ("site", "dist"),
    ("site", ".output"),
    ("site", ".vercel"),
    ("site", ".vinxi"),
    ("site", ".nitro"),
    ("site", ".wrangler"),
    ("site", ".pages"),
    ("site", ".pages-build"),
    ("site", "node_modules"),
}
heavy_nested_dirs = {".git", "node_modules", ".next", ".turbo", ".venv"}
override_names = {".gitleaks.toml", ".gitleaksignore"}

# In non-git mode only, skip the two pinned offline ML models ONLY if their
# streaming SHA-256 matches the exact pinned digest, and skip large (>= 1 MiB)
# unambiguous binary media assets ONLY when magic header bytes match their
# extension (never skipping plaintext masquerading with a binary extension, and
# never skipping .oma JSON documents or .safetensors JSON headers).
pinned_onnx_sha256 = {
    "assets/models/u2netp.onnx": "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
    "assets/models/realesr-general-x4v3.onnx": "74b0bf4bdad2868e256ef722980586b7ff1a8b2c9ba0b8e526498cd28acf5b80",
}
media_min_bytes = 1024 * 1024
media_exts = {".mp4", ".mov", ".webm", ".png", ".jpg", ".jpeg", ".webp"}


def matches_media_magic(ext, head):
    if ext == ".png":
        return head.startswith(b"\x89PNG\r\n\x1a\n")
    if ext in (".jpg", ".jpeg"):
        return head.startswith(b"\xff\xd8\xff")
    if ext == ".webp":
        return len(head) >= 12 and head[:4] == b"RIFF" and head[8:12] == b"WEBP"
    if ext == ".webm":
        return head.startswith(b"\x1a\x45\xdf\xa3")
    if ext in (".mp4", ".mov"):
        return len(head) >= 12 and head[4:8] == b"ftyp"
    return False


def read_nul_paths(path):
    if not path:
        return []
    with open(path, "rb") as f:
        raw = f.read()
    out = []
    for item in raw.split(b"\0"):
        if not item:
            continue
        rel = os.fsdecode(item)
        if rel.startswith("./"):
            rel = rel[2:]
        if not rel:
            sys.stderr.write("ERROR [ci-local]: refusing empty relative path during secret scan\n")
            sys.exit(1)
        out.append(rel)
    return out


def is_heavy_untracked(parts):
    if len(parts) > 1 and parts[0] in heavy_top_dirs:
        return True
    if len(parts) > 2 and (parts[0], parts[1]) in heavy_two_level_dirs:
        return True
    return any(p in heavy_nested_dirs for p in parts[:-1])


dir_flags = os.O_RDONLY | os.O_DIRECTORY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)
leaf_flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_CLOEXEC", 0)
dst_flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_CLOEXEC", 0)


def stage_one(root_fd, scan_root_fd, rel):
    if not rel or rel.startswith("/") or rel == ".":
        sys.stderr.write(f"ERROR [ci-local]: refusing unsafe relative path during secret scan: {rel}\n")
        sys.exit(1)
    parts = rel.split("/")
    if any(p in ("", ".", "..") for p in parts):
        sys.stderr.write(f"ERROR [ci-local]: refusing unsafe path component during secret scan: {rel}\n")
        sys.exit(1)
    if any(p in override_names for p in parts):
        sys.stderr.write(f"ERROR [ci-local]: refusing gitleaks override file during secret scan: {rel}\n")
        sys.exit(1)

    cur_fd = root_fd
    dst_cur_fd = scan_root_fd
    leaf_fd = -1
    dst_fd = -1
    try:
        for comp in parts[:-1]:
            try:
                next_fd = os.open(comp, dir_flags, dir_fd=cur_fd)
            except OSError as exc:
                sys.stderr.write(
                    f"ERROR [ci-local]: refusing unsafe or symlinked directory component '{comp}' in {rel}: {exc}\n"
                )
                sys.exit(1)
            if cur_fd != root_fd:
                os.close(cur_fd)
            cur_fd = next_fd

        try:
            leaf_fd = os.open(parts[-1], leaf_flags, dir_fd=cur_fd)
        except OSError as exc:
            sys.stderr.write(
                f"ERROR [ci-local]: refusing symlink or unreadable file during secret scan: {rel} ({exc})\n"
            )
            sys.exit(1)

        st_fd = os.fstat(leaf_fd)
        if not stat.S_ISREG(st_fd.st_mode):
            sys.stderr.write(f"ERROR [ci-local]: refusing non-regular file during secret scan: {rel}\n")
            sys.exit(1)

        full = os.path.join(repo_dir, *parts)
        try:
            canon = os.path.realpath(full, strict=True)
            st_canon = os.lstat(canon)
        except OSError as exc:
            sys.stderr.write(
                f"ERROR [ci-local]: failed to canonicalize file during secret scan: {rel} ({exc})\n"
            )
            sys.exit(1)
        if canon != os.path.normpath(full) or not canon.startswith(repo_prefix):
            sys.stderr.write(
                f"ERROR [ci-local]: refusing file resolving outside repo or via symlink: {rel} -> {canon}\n"
            )
            sys.exit(1)
        if (st_fd.st_dev, st_fd.st_ino) != (st_canon.st_dev, st_canon.st_ino):
            sys.stderr.write(
                f"ERROR [ci-local]: refusing file whose inode changed during secret scan: {rel}\n"
            )
            sys.exit(1)

        # In non-git mode, verify large media magic before creating destination dirs.
        head = b""
        ext = os.path.splitext(parts[-1])[1].lower()
        if mode == "nongit" and ext in media_exts and st_fd.st_size >= media_min_bytes:
            head = os.read(leaf_fd, 32)
            if matches_media_magic(ext, head):
                return False

        for comp in parts[:-1]:
            try:
                os.mkdir(comp, 0o700, dir_fd=dst_cur_fd)
            except FileExistsError:
                pass
            next_dst_fd = os.open(comp, dir_flags, dir_fd=dst_cur_fd)
            if dst_cur_fd != scan_root_fd:
                os.close(dst_cur_fd)
            dst_cur_fd = next_dst_fd

        dst_fd = os.open(parts[-1], dst_flags, 0o600, dir_fd=dst_cur_fd)
        pinned_hash = pinned_onnx_sha256.get(rel) if mode == "nongit" else None
        if pinned_hash is not None:
            hasher = hashlib.sha256()
            with os.fdopen(leaf_fd, "rb", closefd=True) as src:
                leaf_fd = -1
                with os.fdopen(dst_fd, "wb", closefd=True) as dst:
                    dst_fd = -1
                    if head:
                        hasher.update(head)
                        dst.write(head)
                    while True:
                        chunk = src.read(1024 * 1024)
                        if not chunk:
                            break
                        hasher.update(chunk)
                        dst.write(chunk)
            if hasher.hexdigest() == pinned_hash:
                os.unlink(parts[-1], dir_fd=dst_cur_fd)
                return False
            return True

        with os.fdopen(leaf_fd, "rb", closefd=True) as src:
            leaf_fd = -1
            with os.fdopen(dst_fd, "wb", closefd=True) as dst:
                dst_fd = -1
                if head:
                    dst.write(head)
                shutil.copyfileobj(src, dst, length=1024 * 1024)
        return True
    finally:
        if dst_fd >= 0:
            os.close(dst_fd)
        if leaf_fd >= 0:
            os.close(leaf_fd)
        if dst_cur_fd != scan_root_fd:
            os.close(dst_cur_fd)
        if cur_fd != root_fd:
            os.close(cur_fd)


root_fd = os.open(repo_dir, dir_flags)
scan_root_fd = os.open(scan_dir, dir_flags)
try:
    seen = set()
    copied = 0

    for rel in read_nul_paths(tracked_path):
        if rel in seen:
            continue
        seen.add(rel)
        parts = rel.split("/")
        if ".git" in parts[:-1]:
            continue
        if stage_one(root_fd, scan_root_fd, rel):
            copied += 1

    for rel in read_nul_paths(untracked_path):
        if rel in seen:
            continue
        seen.add(rel)
        parts = rel.split("/")
        if is_heavy_untracked(parts):
            continue
        if stage_one(root_fd, scan_root_fd, rel):
            copied += 1
finally:
    os.close(scan_root_fd)
    os.close(root_fd)

sys.stdout.write(str(copied))
PY
}

run_gitleaks_git() {
  env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
    TMPDIR="$CI_WORK/tmp" TMP="$CI_WORK/tmp" TEMP="$CI_WORK/tmp" \
    gitleaks git --no-banner --no-color --redact --ignore-gitleaks-allow \
    --gitleaks-ignore-path "$EMPTY_IGNORE" "$@"
}

run_gitleaks_dir() {
  env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
    TMPDIR="$CI_WORK/tmp" TMP="$CI_WORK/tmp" TEMP="$CI_WORK/tmp" \
    gitleaks dir --max-archive-depth 2 --no-banner --no-color --redact \
    --ignore-gitleaks-allow --gitleaks-ignore-path "$EMPTY_IGNORE" "$@"
}

run_gitleaks_scan() {
  detect_git_repo
  safe_rm_dir "$CI_WORK/wt-scan"
  mkdir -p -m 700 -- "$CI_WORK/wt-scan"

  local scans_run=0
  local copied=0
  if (( IN_GIT_REPO == 1 )); then
    local staged_rc=0
    git diff --cached --quiet -- || staged_rc=$?
    if (( staged_rc == 1 )); then
      printf 'Scanning staged changes with gitleaks...\n'
      run_gitleaks_git --staged
      scans_run=$((scans_run + 1))
    elif (( staged_rc > 1 )); then
      die "git diff --cached --quiet failed with exit code $staged_rc"
    fi

    if git rev-parse --verify HEAD >/dev/null 2>&1; then
      local remotes
      remotes="$(git remote)" || die "git remote failed during gitleaks scan"
      if [[ -n "$remotes" ]]; then
        printf 'Scanning HEAD commit with gitleaks...\n'
        run_gitleaks_git --log-opts="-n 1"
        scans_run=$((scans_run + 1))

        local unpushed
        unpushed="$(git rev-list HEAD --not --remotes)" || die "git rev-list HEAD --not --remotes failed"
        if [[ -n "$unpushed" ]]; then
          printf 'Scanning unpushed commits (HEAD --not --remotes) with gitleaks...\n'
          run_gitleaks_git --log-opts="HEAD --not --remotes"
          scans_run=$((scans_run + 1))
        fi
      else
        printf 'Scanning local commit history (no git remotes configured) with gitleaks...\n'
        run_gitleaks_git --log-opts="HEAD"
        scans_run=$((scans_run + 1))
      fi
    fi

    # Note: git ls-files --exclude-standard intentionally skips local gitignored
    # files (e.g., local .env*) in git mode so developer local secrets do not
    # break CI; force-added/staged/tracked files are scanned above/below, and
    # non-git mode scans all files present in the tree.
    local wt_tracked="$CI_WORK/wt-tracked.nul"
    local wt_untracked="$CI_WORK/wt-untracked.nul"
    git diff --no-renames -z --name-only --diff-filter=d > "$wt_tracked"
    git ls-files -z --others --exclude-standard > "$wt_untracked"

    copied="$(copy_for_scan_batch git "$wt_tracked" "$wt_untracked")"
    if (( copied > 0 )); then
      printf 'Scanning %d unstaged/untracked working-tree file(s) with gitleaks dir...\n' "$copied"
      run_gitleaks_dir -- "$CI_WORK/wt-scan"
      scans_run=$((scans_run + 1))
    fi

    (( scans_run > 0 )) || die "No commits, staged changes, or working-tree files were scanned by gitleaks in $REPO_DIR"
  else
    local nongit_files="$CI_WORK/nongit-files.nul"
    find . \
      \( -type d \( \
        -name '.git' -o -name 'node_modules' -o -name '.next' -o -name '.turbo' -o -name '.venv' \
        -o -path './target' -o -path './dist' -o -path './.artifacts' -o -path './artifacts' \
        -o -path './.worktrees' -o -path './.qa-runs' -o -path './.test-scratch' -o -path './.cache' \
        -o -path './.vite' -o -path './.tmp-brush' -o -path './.t' -o -path './profiles' \
        -o -path './.fallow' -o -path './.vercel' -o -path './.convex' \
        -o -path './remotion/out' -o -path './site/dist' -o -path './site/.output' \
        -o -path './site/.vercel' -o -path './site/.vinxi' -o -path './site/.nitro' \
        -o -path './site/.wrangler' -o -path './site/.pages' -o -path './site/.pages-build' \
      \) -prune \) \
      -o \( ! -type d \) -print0 > "$nongit_files"

    copied="$(copy_for_scan_batch nongit "" "$nongit_files")"
    (( copied > 0 )) || die "No files found to scan in non-git directory $REPO_DIR"
    printf 'Scanning %d non-git file(s) with gitleaks dir...\n' "$copied"
    run_gitleaks_dir -- "$CI_WORK/wt-scan"
  fi
}

# Fail-fast gitleaks preflight BEFORE heavy Cargo stages (override check first
# so rogue .gitleaks.toml/.gitleaksignore files fail even if gitleaks is absent).
if (( SKIP_GITLEAKS == 0 )); then
  run_stage "gitleaks override preflight" check_no_gitleaks_overrides
  command -v gitleaks >/dev/null 2>&1 \
    || die "gitleaks is required on PATH (pass --skip-gitleaks or FLEET_CI_SKIP_GITLEAKS=1 outside strict mode to bypass)"
  detect_git_repo
else
  warn "Skipping gitleaks secret scan (--skip-gitleaks / FLEET_CI_SKIP_GITLEAKS=1)"
fi

for tool in cargo node; do
  command -v "$tool" >/dev/null 2>&1 || die "Required tool not found on PATH: $tool"
done

# 5.7 GB RAM / zram-safe defaults. Never set custom RUSTFLAGS so existing warm
# target/ caches stay valid.
export CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-never}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-2}"
require_pos_int "RUST_TEST_THREADS" "$RUST_TEST_THREADS"
require_pos_int "RAYON_NUM_THREADS" "$RAYON_NUM_THREADS"

if [[ -n "${CARGO_BUILD_JOBS:-}" ]]; then
  require_pos_int "CARGO_BUILD_JOBS" "$CARGO_BUILD_JOBS"
else
  avail_mb="$(mem_avail_mb)"
  if [[ "$avail_mb" =~ ^[0-9]+$ ]] && (( avail_mb >= 2560 )); then
    CARGO_BUILD_JOBS=2
  else
    CARGO_BUILD_JOBS=1
  fi
fi
export CARGO_BUILD_JOBS

if (( env_temp_clone == 1 )) && [[ -z "${CARGO_INCREMENTAL:-}" ]]; then
  export CARGO_INCREMENTAL=0
fi

declare -a cargo_lock_args=(--locked)
if (( CARGO_OFFLINE == 1 )); then
  cargo_lock_args=(--frozen)
fi

declare -a clippy_tail=()
if (( CLIPPY_DENY_WARNINGS == 1 )); then
  clippy_tail=(-- -D warnings)
fi

printf '[ci-local] repo=%s cargo=%s node=%s jobs=%s test_threads=%s rayon=%s lock=%s strict=%d gitleaks=%d tmpdir=%s\n' \
  "$REPO_DIR" "$(cargo --version)" "$(node --version)" \
  "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" "$RAYON_NUM_THREADS" \
  "${cargo_lock_args[*]}" "$STRICT" "$((1 - SKIP_GITLEAKS))" "$TMPDIR"

# Stage 1: Shell syntax checks on CI and release entrypoints.
check_shell_syntax() {
  bash -n -- scripts/ci-local.sh scripts/zig-cc \
    scripts/zig-cc-aarch64 scripts/zig-cxx-aarch64 \
    scripts/zig-cc-x86_64 scripts/zig-cxx-x86_64 \
    scripts/zig-ar scripts/zig-ranlib
  sh -n -- scripts/release.sh scripts/prepare-ml-runtime.sh scripts/package-installer.sh
}
run_stage "shell syntax check" check_shell_syntax

# Stage 2: Workspace lib + main binary Clippy (avoids heavy src/bin/*_qa harnesses).
run_stage "cargo clippy (${cargo_lock_args[*]} --workspace --lib --bin omadesign)" \
  cargo clippy "${cargo_lock_args[@]}" --workspace --lib --bin omadesign "${clippy_tail[@]}"

# Stage 3: Native FFI bridge soundness tests (Little CMS + LibRaw).
FFI_CRATES=(omadesign-lcms omadesign-libraw)
run_stage "cargo test native FFI (${FFI_CRATES[*]})" \
  cargo test "${cargo_lock_args[@]}" -p omadesign-lcms -p omadesign-libraw --lib -- \
    --test-threads="$RUST_TEST_THREADS"

# Stage 4: Workspace lib tests, serialized per heavy crate so at most one
# multi-hundred-MB GNU ld link runs at a time under fleet-ci MemoryMax=3200M.
SMALL_CRATES=(omadesign-core omadesign-scene3d omadesign-ml omadesign-affinity)
HEAVY_CRATES=(omadesign-engine omadesign-plugins omadesign-clipboard omadesign-content omadesign)

verify_workspace_coverage() {
  local -a scheduled=("${FFI_CRATES[@]}" "${SMALL_CRATES[@]}" "${HEAVY_CRATES[@]}")
  cargo metadata "${cargo_lock_args[@]}" --no-deps --format-version 1 \
    | node -e '
const fs = require("node:fs");
const scheduled = new Set(process.argv.slice(1));
const meta = JSON.parse(fs.readFileSync(0, "utf8"));
const actual = new Set(
  meta.packages
    .filter(p => meta.workspace_members.includes(p.id))
    .map(p => p.name)
);
const missing = [...actual].filter(n => !scheduled.has(n)).sort();
const extra = [...scheduled].filter(n => !actual.has(n)).sort();
if (missing.length || extra.length) {
  console.error("Workspace crate test coverage drift:", { missing, extra });
  process.exit(1);
}
console.log(`Verified 100% workspace coverage (${actual.size} crates): ${[...actual].sort().join(", ")}`);
' "${scheduled[@]}"
}
run_stage "verify workspace crate coverage" verify_workspace_coverage

run_stage "cargo test small crates (${SMALL_CRATES[*]})" \
  cargo test "${cargo_lock_args[@]}" \
    -p omadesign-core -p omadesign-scene3d -p omadesign-ml -p omadesign-affinity \
    --lib -- --test-threads="$RUST_TEST_THREADS"

INKSCAPE_SKIP_TEST="text::svg_type::tests::svg_type_independent_appearance_and_editable_export"
declare -a engine_test_extra=()
if ! command -v inkscape >/dev/null 2>&1 || ! command -v rsvg-convert >/dev/null 2>&1; then
  if (( REQUIRE_INKSCAPE == 1 )); then
    die "inkscape and rsvg-convert are required for $INKSCAPE_SKIP_TEST (--strict / FLEET_CI_REQUIRE_INKSCAPE=1)"
  fi
  warn "inkscape or rsvg-convert not installed; skipping $INKSCAPE_SKIP_TEST"
  engine_test_extra=(--skip "$INKSCAPE_SKIP_TEST")
fi

for crate in "${HEAVY_CRATES[@]}"; do
  if [[ "$crate" == "omadesign-engine" && "${#engine_test_extra[@]}" -gt 0 ]]; then
    run_stage "cargo test -p $crate --lib (skipping inkscape test)" \
      cargo test "${cargo_lock_args[@]}" -p "$crate" --lib -- \
        --test-threads="$RUST_TEST_THREADS" "${engine_test_extra[@]}"
  else
    run_stage "cargo test -p $crate --lib" \
      cargo test "${cargo_lock_args[@]}" -p "$crate" --lib -- \
        --test-threads="$RUST_TEST_THREADS"
  fi
done

# Stage 5: Deterministic Node qualification, version, and CI/release contract tests.
run_stage "node suite, version & ci-local tests" \
  node --test scripts/suite/*.test.mjs scripts/version.test.mjs scripts/ci-local.test.mjs

check_qualify_plan() {
  node scripts/qualify-suite.mjs plan --lane candidate | node -e '
const fs = require("node:fs");
const plan = JSON.parse(fs.readFileSync(0, "utf8"));
if (plan.lane !== "candidate" || plan.full !== true) {
  console.error("Unexpected candidate qualification plan:", plan);
  process.exit(1);
}
console.log(`qualify-suite plan OK: lane=${plan.lane} full=${plan.full} ids=${(plan.ids || []).length} cohorts=${(plan.cohorts || []).length} owner_gates=${(plan.owner_gates || []).length}`);
'
}
run_stage "qualify-suite candidate plan" check_qualify_plan

run_stage "raw-qualification self-test" \
  node scripts/raw-qualification.mjs self-test

# Stage 6: Post-build fail-closed gitleaks override check + secret scan.
if (( SKIP_GITLEAKS == 0 )); then
  run_stage "gitleaks override check" check_no_gitleaks_overrides
  run_stage "gitleaks secret scan" run_gitleaks_scan
fi

printf '\n[ci-local] ALL STAGES PASSED (%d stages)\n' "$stages_run"
