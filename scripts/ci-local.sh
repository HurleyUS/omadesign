#!/usr/bin/env bash
# Local CI verification suite for Omadesign (HurleyUS/omadesign).
# Designed for hpeliteclient (5.7 GB RAM / zram) and fleet-ci/run-ci.sh.
#
# Recommended invocation (handles flock, RAM/swap guard, cgroup, logging):
#   ~/Projects/fleet-ci/run-ci.sh --script ~/Projects/omadesign/scripts/ci-local.sh ~/Projects/omadesign
#   (Pass --no-pull when testing an uncommitted tree or local-only branch; pass
#   --build-timeout 1800 on cold/large-rebuild runs.)
#
# Standalone invocation should serialize heavy builds with:
#   flock -o -w 600 /tmp/fleet-ci-heavy.lock nice -n 10 bash scripts/ci-local.sh
set -euo pipefail

unset CDPATH GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES

usage() {
  cat <<'USAGE'
Usage: scripts/ci-local.sh [options]

Run Omadesign's deterministic, OOM-safe local CI verification suite.

Options:
  --strict           Require optional tools (inkscape, rsvg-convert)
                     and pass `-D warnings` to cargo clippy
  --skip-gitleaks    Skip the gitleaks secret scan stage (otherwise required)
  --frozen           Pass `--frozen` (`--locked --offline`) to Cargo
  -h, --help         Show this help and exit

Environment overrides (FLEET_CI_* pass through fleet-ci/run-ci.sh):
  FLEET_CI_REPO_DIR              Override target repository root (non-symlink)
  FLEET_CI_STRICT=1              Equivalent to --strict
  FLEET_CI_REQUIRE_INKSCAPE=1    Fail if inkscape/rsvg-convert is absent
  OMADESIGN_CI_REQUIRE_INKSCAPE=1 Alias for FLEET_CI_REQUIRE_INKSCAPE=1
  FLEET_CI_SKIP_GITLEAKS=1       Equivalent to --skip-gitleaks
  FLEET_CI_CLIPPY_DENY_WARNINGS=1 Pass `-D warnings` to cargo clippy
  FLEET_CI_CARGO_OFFLINE=1       Equivalent to --frozen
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

is_truthy() {
  [[ "${1:-0}" == "1" ]]
}

bootstrap_path() {
  local new_path="" entry
  local -a preferred=(
    "$HOME/.local/bin"
    "$HOME/.vite-plus/bin"
    "$HOME/.bun/bin"
    "$HOME/.cargo/bin"
    "$HOME/.local/share/pnpm"
    "$HOME/.local/share/mise/shims"
  )
  for entry in "${preferred[@]}"; do
    if [[ -d "$entry" ]]; then
      case ":${new_path}:" in
        *":$entry:"*) ;;
        *) new_path="${new_path:+$new_path:}$entry" ;;
      esac
    fi
  done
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

STRICT=0
SKIP_GITLEAKS=0
REQUIRE_INKSCAPE=0
CLIPPY_DENY_WARNINGS=0
CARGO_OFFLINE=0

if is_truthy "${FLEET_CI_STRICT:-0}"; then STRICT=1; fi
if is_truthy "${FLEET_CI_SKIP_GITLEAKS:-0}"; then SKIP_GITLEAKS=1; fi
if is_truthy "${FLEET_CI_REQUIRE_INKSCAPE:-0}" || is_truthy "${OMADESIGN_CI_REQUIRE_INKSCAPE:-0}"; then
  REQUIRE_INKSCAPE=1
fi
if is_truthy "${FLEET_CI_CLIPPY_DENY_WARNINGS:-0}"; then CLIPPY_DENY_WARNINGS=1; fi
if is_truthy "${FLEET_CI_CARGO_OFFLINE:-0}"; then CARGO_OFFLINE=1; fi

while (( $# > 0 )); do
  case "$1" in
    --strict) STRICT=1; shift ;;
    --skip-gitleaks) SKIP_GITLEAKS=1; shift ;;
    --frozen) CARGO_OFFLINE=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) die_usage "Unknown option: $1 (use --help for usage)" ;;
  esac
done

if (( STRICT == 1 )); then
  REQUIRE_INKSCAPE=1
  CLIPPY_DENY_WARNINGS=1
fi

bootstrap_path

SCRIPT_SOURCE="${BASH_SOURCE[0]}"
[[ -f "$SCRIPT_SOURCE" && ! -L "$SCRIPT_SOURCE" ]] || die "Refusing missing or symlinked script path: $SCRIPT_SOURCE"
SCRIPT_DIR="$(cd -- "$(dirname -- "$SCRIPT_SOURCE")" && pwd)"

if [[ -n "${FLEET_CI_REPO_DIR:-}" ]]; then
  [[ -d "$FLEET_CI_REPO_DIR" && ! -L "$FLEET_CI_REPO_DIR" ]] \
    || die "FLEET_CI_REPO_DIR must be an existing non-symlink directory: $FLEET_CI_REPO_DIR"
  REPO_DIR="$(realpath -e -- "$FLEET_CI_REPO_DIR")"
else
  REPO_DIR="$(realpath -e -- "$SCRIPT_DIR/..")"
fi

cd -- "$REPO_DIR"
[[ -f Cargo.toml && ! -L Cargo.toml ]] || die "Cargo.toml not found in $REPO_DIR"

# Fail-fast required tool checks (gitleaks fails closed unless explicitly skipped).
for tool in cargo node git; do
  command -v "$tool" >/dev/null 2>&1 || die "Required tool not found on PATH: $tool"
done
if (( SKIP_GITLEAKS == 0 )) && ! command -v gitleaks >/dev/null 2>&1; then
  die "gitleaks not found on PATH (install gitleaks or pass --skip-gitleaks / FLEET_CI_SKIP_GITLEAKS=1)"
fi

# Ensure disk-backed TMPDIR under $HOME (avoid RAM-backed /tmp tmpfs and satisfy
# tests asserting paths under /home).
CI_TMPDIR=""
cleanup() {
  if [[ -n "$CI_TMPDIR" && -d "$CI_TMPDIR" ]]; then
    rm -rf -- "$CI_TMPDIR"
  fi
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

if [[ -z "${TMPDIR:-}" || "$TMPDIR" != "$HOME/"* || ! -d "$TMPDIR" || -L "$TMPDIR" ]]; then
  [[ ! -L "$HOME/.cache" ]] || die "Refusing symlink cache directory: $HOME/.cache"
  mkdir -p "$HOME/.cache"
  old_umask="$(umask)"
  umask 077
  CI_TMPDIR="$(mktemp -d "$HOME/.cache/omadesign-ci-tmp.XXXXXX")"
  umask "$old_umask"
  export TMPDIR="$CI_TMPDIR"
  export TMP="$CI_TMPDIR"
  export TEMP="$CI_TMPDIR"
fi
mkdir -p "$REPO_DIR/.test-scratch"

# 5.7 GB RAM / zram-safe defaults. Never set custom RUSTFLAGS so existing warm
# target/ caches stay valid.
export CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-never}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-2}"

if [[ -z "${CARGO_BUILD_JOBS:-}" ]]; then
  avail_mb="$(mem_avail_mb)"
  if [[ "$avail_mb" =~ ^[0-9]+$ ]] && (( avail_mb >= 2560 )); then
    CARGO_BUILD_JOBS=2
  else
    CARGO_BUILD_JOBS=1
  fi
fi
export CARGO_BUILD_JOBS

if [[ "${FLEET_CI_TEMP_CLONE:-0}" == "1" && -z "${CARGO_INCREMENTAL:-}" ]]; then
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

printf '[ci-local] repo=%s cargo=%s node=%s jobs=%s test_threads=%s rayon=%s lock=%s tmpdir=%s\n' \
  "$REPO_DIR" "$(cargo --version)" "$(node --version)" \
  "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" "$RAYON_NUM_THREADS" \
  "${cargo_lock_args[*]}" "$TMPDIR"

# Stage 1: Shell syntax checks on CI and release entrypoints.
check_shell_syntax() {
  bash -n -- scripts/ci-local.sh scripts/zig-cc
  sh -n -- scripts/release.sh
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

# Stage 5: Deterministic Node qualification & contract tests.
run_stage "node suite & version tests" \
  node --test scripts/suite/*.test.mjs scripts/version.test.mjs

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

# Stage 6: Secret scan guard (gitleaks).
if (( SKIP_GITLEAKS == 0 )); then
  check_no_gitleaks_overrides() {
    local p
    for p in .gitleaks.toml .gitleaksignore; do
      if [[ -e "$p" || -L "$p" ]]; then
        die "Refusing unexpected gitleaks override file in repository root: $p"
      fi
    done
    printf 'No gitleaks override files found.\n'
  }
  run_stage "gitleaks override check" check_no_gitleaks_overrides

  run_gitleaks_guard() {
    local in_git=0
    if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
      in_git=1
    fi
    if (( in_git == 0 )); then
      warn "Not inside a git work tree; skipping gitleaks git scan"
      return 0
    fi

    local staged_rc=0
    git diff --cached --quiet -- || staged_rc=$?
    if (( staged_rc == 1 )); then
      printf 'Scanning staged changes with gitleaks...\n'
      env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
        gitleaks git --staged --no-banner --redact --ignore-gitleaks-allow
    elif (( staged_rc > 1 )); then
      die "git diff --cached --quiet failed with exit code $staged_rc"
    fi

    if git rev-parse --verify HEAD >/dev/null 2>&1; then
      printf 'Scanning HEAD commit with gitleaks...\n'
      env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
        gitleaks git --no-banner --redact --ignore-gitleaks-allow --log-opts="-n 1"

      if [[ -n "$(git remote 2>/dev/null || true)" ]] \
        && [[ -n "$(git rev-list HEAD --not --remotes 2>/dev/null || true)" ]]; then
        printf 'Scanning unpushed commits (HEAD --not --remotes) with gitleaks...\n'
        env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
          gitleaks git --no-banner --redact --ignore-gitleaks-allow --log-opts="HEAD --not --remotes"
      fi
    fi
  }
  run_stage "gitleaks secret guard" run_gitleaks_guard
fi

printf '\n[ci-local] ALL STAGES PASSED (%d stages)\n' "$stages_run"
