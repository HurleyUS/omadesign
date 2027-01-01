#!/usr/bin/env bash
# Local CI verification suite for Omadesign (HurleyUS/omadesign).
# Designed for hpeliteclient (5.7 GB RAM / zram) and fleet-ci/run-ci.sh (R2 fail-closed).
#
# Recommended invocation (handles flock, RAM/swap guard, cgroup, logging):
#   FLEET_CI_STRICT=1 CARGO_BUILD_JOBS=2 ~/Projects/fleet-ci/run-ci.sh \
#     --no-pull --build-timeout 2700 ~/Projects/omadesign
#   (Omit --no-pull on a clean tracking branch; use --build-timeout 2700 on
#   cold or workspace-lint rebuild runs.)
#
# Standalone invocation should serialize heavy builds externally (do NOT
# self-lock inside this script, or run-ci.sh would deadlock):
#   flock -o -w 600 /tmp/fleet-ci-heavy.lock nice -n 10 bash scripts/ci-local.sh
# Scrub any inherited exported shell functions (BASH_FUNC_*) and hostile shell
# options BEFORE enabling strict mode or invoking builtins/binaries so callers
# cannot shadow set, unset, builtin, command, compgen, read, true, :, shopt,
# export, exec, break, env, find, bash, sh, git, python3, cargo, rustc, node,
# or gitleaks — even under simultaneous shadowing, TMOUT, hostile
# SHELLOPTS/BASHOPTS, or POSIXLY_CORRECT smuggling.
POSIXLY_CORRECT=1
unset -f -- unset builtin command compgen read set true : shopt export exec break 2>/dev/null || :
set +o posix +o errexit +o nounset +o pipefail +o allexport +o noclobber +o noglob +o keyword +o xtrace +o verbose +o monitor +o errtrace +o functrace +o physical +o histexpand
builtin export -n -- SHELLOPTS BASHOPTS 2>/dev/null || builtin true
builtin unset -v -- POSIXLY_CORRECT TMOUT BASH_COMPAT PS4 GLOBIGNORE FUNCNEST EXECIGNORE _fleet_ci_fd0 _fleet_ci_fd1 _fleet_ci_fd2 _fleet_ci_fd2_closed _fleet_ci_fn _fleet_ci_env _fleet_ci_env_bin
builtin shopt -u inherit_errexit nocasematch nocaseglob nullglob failglob dotglob extglob globstar localvar_inherit localvar_unset lastpipe xpg_echo expand_aliases execfail extdebug cdable_vars assoc_expand_once array_expand_once varredir_close bash_source_fullpath compat31 compat32 compat40 compat41 compat42 compat43 compat44 2>/dev/null || builtin true
# Track whether FD 2 started closed (or Bash 5.3 opened the script file O_RDONLY
# onto a closed FD 2) so BASH_XTRACEFD restore and procsub teardown never leave
# an O_RDONLY script or pipe descriptor attached to FD 2.
_fleet_ci_fd2_closed=0
if ! { builtin true 9>&2; }; then
  _fleet_ci_fd2_closed=1
elif [[ -r /proc/self/fdinfo/2 ]]; then
  while IFS=$' \t' builtin read -r _fleet_ci_fn _fleet_ci_env _fleet_ci_env_bin; do
    if [[ "$_fleet_ci_fn" == "flags:" ]]; then
      case "$_fleet_ci_env" in
        ''|*[!0-7]*) ;;
        *) if (( (8#"$_fleet_ci_env" & 3) == 0 )); then _fleet_ci_fd2_closed=1; fi ;;
      esac
      builtin break
    fi
  done < /proc/self/fdinfo/2
  builtin unset -v -- _fleet_ci_fn _fleet_ci_env _fleet_ci_env_bin
fi
# Bash 5.3 closes the descriptor named by BASH_XTRACEFD when unset; preserve
# any open standard FDs (0/1/2) via plain `exec` (never `builtin exec`, which
# does not persist {var} redirections) and leave closed FDs closed.
if [[ -n "${BASH_XTRACEFD+x}" ]]; then
  _fleet_ci_fd0="" _fleet_ci_fd1="" _fleet_ci_fd2=""
  if { builtin true 9<&0; } 2>/dev/null; then exec {_fleet_ci_fd0}<&0; fi
  if { builtin true 9>&1; } 2>/dev/null; then exec {_fleet_ci_fd1}>&1; fi
  if (( _fleet_ci_fd2_closed == 0 )) && { builtin true 9>&2; }; then exec {_fleet_ci_fd2}>&2; fi
  builtin unset -v -- BASH_XTRACEFD
  if [[ -n "$_fleet_ci_fd0" ]]; then exec 0<&"$_fleet_ci_fd0" {_fleet_ci_fd0}<&-; fi
  if [[ -n "$_fleet_ci_fd1" ]]; then exec 1>&"$_fleet_ci_fd1" {_fleet_ci_fd1}>&-; fi
  if [[ -n "$_fleet_ci_fd2" ]]; then exec 2>&"$_fleet_ci_fd2" {_fleet_ci_fd2}>&-; fi
  builtin unset -v -- _fleet_ci_fd0 _fleet_ci_fd1 _fleet_ci_fd2
fi
while IFS= builtin read -r _fleet_ci_fn; do
  if [[ -n "$_fleet_ci_fn" ]]; then
    builtin unset -f -- "$_fleet_ci_fn"
  fi
done < <(builtin compgen -A function || builtin true)
builtin wait "$!" 2>/dev/null || builtin true
builtin unset -v -- _fleet_ci_fn
builtin export -n -- IFS 2>/dev/null || builtin true
IFS=$' \t\n'
builtin set -euo pipefail
_fleet_ci_env_bin=""
if [[ -f /usr/bin/env && -x /usr/bin/env ]]; then
  _fleet_ci_env_bin="/usr/bin/env"
elif [[ -f /bin/env && -x /bin/env ]]; then
  _fleet_ci_env_bin="/bin/env"
else
  _fleet_ci_env_bin="$(builtin type -P -- env 2>/dev/null || builtin true)"
  if [[ -z "$_fleet_ci_env_bin" || "$_fleet_ci_env_bin" != /* || ! -f "$_fleet_ci_env_bin" || ! -x "$_fleet_ci_env_bin" ]]; then
    builtin printf 'ERROR [ci-local]: required env binary not found for residual BASH_FUNC_* check\n' >&2 || builtin true
    builtin exit 1
  fi
fi
while IFS= builtin read -r -d '' _fleet_ci_env || [[ -n "$_fleet_ci_env" ]]; do
  if [[ "${_fleet_ci_env%%=*}" == BASH_FUNC_* ]]; then
    builtin printf 'ERROR [ci-local]: refusing residual BASH_FUNC_* environment variable: %s\n' "${_fleet_ci_env%%=*}" >&2 || builtin true
    builtin exit 1
  fi
done < <("$_fleet_ci_env_bin" -0)
builtin wait "$!"
if (( _fleet_ci_fd2_closed == 1 )); then
  exec 2>&-
fi
builtin unset -v -- _fleet_ci_env _fleet_ci_env_bin _fleet_ci_fn _fleet_ci_fd2_closed

# Capture documented standalone alias before scrubbing ambient OMADESIGN_* vars.
# Clear any caller-exported attribute first so it never leaks to child processes.
builtin unset -v -- _saved_oma_require_inkscape
_saved_oma_require_inkscape="${OMADESIGN_CI_REQUIRE_INKSCAPE:-}"

builtin unset -v -- CDPATH BASH_ENV ENV GLOBIGNORE FUNCNEST EXECIGNORE BASH_COMPAT \
  TAR_OPTIONS UNZIP UNZIPOPT GZIP BZIP BZIP2 XZ_OPT XZ_DEFAULTS \
  DISPLAY WAYLAND_DISPLAY DBUS_SESSION_BUS_ADDRESS \
  HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK \
  XDG_CURRENT_DESKTOP XDG_SESSION_TYPE DESKTOP_SESSION \
  TMP TEMP CI_TMPDIR CI_WORK CLEANUP_DONE BASE_TMPDIR EMPTY_IGNORE \
  STRICT SKIP_GITLEAKS REQUIRE_GITLEAKS REQUIRE_INKSCAPE CLIPPY_DENY_WARNINGS CARGO_OFFLINE \
  CLI_STRICT CLI_SKIP_GITLEAKS CLI_FROZEN \
  env_strict env_skip_gitleaks env_require_gitleaks env_require_inkscape \
  env_oma_require_inkscape env_clippy_deny_warnings env_cargo_offline env_temp_clone \
  avail_mb old_umask tmp_fs tmp_canon cache_canon cache_dir use_caller_tmp \
  _mk_dir _mk_rc _mk_canon _py_rc _active_repo stages_run IN_GIT_REPO \
  SCRIPT_SOURCE INVOKED_SCRIPT SCRIPT_PARENT INVOKED_PARENT \
  SCRIPT_DIR INVOKED_DIR SCRIPT_REPO_PARENT SCRIPT_REPO_DIR CANON_HOME REPO_DIR \
  FIND_PRUNE_ARGS cargo_lock_args clippy_tail FFI_CRATES DOMAIN_CRATES CLIPPY_OTHER_CRATES \
  SMALL_CRATES HEAVY_CRATES clippy_stage_label domain_pkg_args crate \
  INKSCAPE_SKIP_TEST engine_test_extra mjs \
  READLINK_BIN PYTHON_BIN PYTHON3_BIN ENV_BIN FIND_BIN MKTEMP_BIN DIRNAME_BIN STAT_BIN \
  GIT_BIN GITLEAKS_BIN BASH_BIN SH_BIN CARGO_BIN RUSTC_BIN NODE_BIN \
  _fleet_ci_fd0 _fleet_ci_fd1 _fleet_ci_fd2 _fleet_ci_fd2_closed \
  _fleet_ci_fn _fleet_ci_env _fleet_ci_env_bin
for _ci_var in \
  "${!GIT_@}" \
  "${!GITLEAKS_@}" \
  "${!PYTHON@}" \
  "${!OMADESIGN_@}" \
  "${!OMA_@}" \
  "${!HOST_XDG_@}" \
  "${!NODE_@}" \
  "${!NPM_@}" \
  "${!npm_@}" \
  "${!BUN_@}" \
  "${!CLIPPY_@}"; do
  builtin unset -v -- "$_ci_var"
done
for _ci_var in "${!CARGO@}" "${!RUST@}"; do
  case "$_ci_var" in
    CARGO_HOME|CARGO_TARGET_DIR|CARGO_BUILD_JOBS|CARGO_INCREMENTAL|CARGO_TERM_COLOR|\
    RUSTUP_HOME|RUSTUP_TOOLCHAIN|RUST_BACKTRACE|RUST_LOG|RUST_TEST_THREADS) ;;
    *) builtin unset -v -- "$_ci_var" ;;
  esac
done
builtin unset -v -- _ci_var

export PYTHONDONTWRITEBYTECODE=1

usage() {
  cat <<'USAGE'
Usage: scripts/ci-local.sh [options]

Run Omadesign's deterministic, OOM-safe, R2 fail-closed local CI verification suite.

Options:
  --strict           Enforce strict R2 fail-closed mode: forbids --skip-gitleaks /
                     FLEET_CI_SKIP_GITLEAKS=1 and enforces workspace forbid/deny lints
                     (optional host tools and full-workspace -D warnings remain explicit opt-ins)
  --skip-gitleaks    Skip the gitleaks override check and secret scan (forbidden in
                     strict mode or when FLEET_CI_REQUIRE_GITLEAKS=1)
  --frozen           Pass `--frozen` (`--locked --offline`) to Cargo
  -h, --help         Show this help and exit

Environment overrides (FLEET_CI_* pass through fleet-ci/run-ci.sh):
  FLEET_CI_REPO_DIR               Override target repository root (non-symlink)
  FLEET_CI_STRICT=1               Equivalent to --strict (0|1)
  FLEET_CI_REQUIRE_INKSCAPE=1     Fail if inkscape/rsvg-convert is absent (0|1)
  OMADESIGN_CI_REQUIRE_INKSCAPE=1 Standalone alias for FLEET_CI_REQUIRE_INKSCAPE=1
                                  (0|1; stripped by fleet-ci/run-ci.sh)
  FLEET_CI_SKIP_GITLEAKS=1        Equivalent to --skip-gitleaks (0|1; forbidden in strict mode)
  FLEET_CI_REQUIRE_GITLEAKS=1     Forbid skipping gitleaks even outside --strict (0|1)
  FLEET_CI_CLIPPY_DENY_WARNINGS=1 Pass `-D warnings` to workspace cargo clippy (0|1)
  FLEET_CI_CARGO_OFFLINE=1        Equivalent to --frozen (0|1)
  FLEET_CI_TEMP_CLONE=1           Disable Cargo incremental compilation on temp clones (0|1)
  CARGO_BUILD_JOBS                Parallel Cargo jobs (default: 2 if >=2560MB avail, else 1)
  RUST_TEST_THREADS               Parallel test threads per binary (default: 2)
  RAYON_NUM_THREADS               Rayon worker threads during tests (default: 2)
USAGE
}

die() {
  printf 'ERROR [ci-local]: %s\n' "$*" >&2 || true
  exit 1
}

die_usage() {
  printf 'ERROR [ci-local]: %s\n' "$*" >&2 || true
  exit 2
}

warn() {
  printf 'WARN [ci-local]: %s\n' "$*" >&2 || true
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

normalize_safe_home() {
  local out_var="$1" h="${HOME:-}"
  while [[ "$h" == *"//"* ]]; do
    h="${h//\/\//\/}"
  done
  while [[ "$h" != "/" && "$h" == */ ]]; do
    h="${h%/}"
  done
  if [[ -n "$h" \
    && "$h" == /* \
    && "$h" != "/" \
    && "$h" != *:* \
    && "$h" != *$'\n'* \
    && "$h" != *$'\r'* \
    && "${h}/" != *"/./"* \
    && "${h}/" != *"/../"* \
    && ! -L "$h" \
    && -d "$h" ]]; then
    printf -v "$out_var" '%s' "$h"
    return 0
  fi
  return 1
}

bootstrap_path() {
  local new_path="" entry entry_norm rest home_clean=""
  local caller_valid=0
  local -a preferred=()
  local -a deferred_shims=()
  local -a home_deferred_shims=()
  if normalize_safe_home home_clean; then
    preferred=(
      "$home_clean/.local/bin"
      "$home_clean/.bun/bin"
      "$home_clean/.cargo/bin"
      "$home_clean/.local/share/pnpm"
    )
    for entry in \
      "$home_clean/.vite-plus/bin" \
      "$home_clean/.local/share/mise/shims" \
      "$home_clean/.asdf/shims"; do
      if [[ -d "$entry" ]]; then
        home_deferred_shims+=("$entry")
      fi
    done
  fi
  for entry in "${preferred[@]+"${preferred[@]}"}"; do
    if [[ -d "$entry" ]]; then
      case ":${new_path}:" in
        *":$entry:"*) ;;
        *) new_path="${new_path:+$new_path:}$entry" ;;
      esac
    fi
  done
  rest="${PATH:-}"
  if [[ -n "$rest" ]]; then
    rest="${rest}:"
    while [[ -n "$rest" ]]; do
      entry="${rest%%:*}"
      rest="${rest#*:}"
      # Drop empty, relative/CWD, CR/LF, root, or '/.'/'/..' entries so tools
      # never resolve from CWD or tainted PATH segments.
      [[ -n "$entry" && "$entry" == /* && "$entry" != *$'\n'* && "$entry" != *$'\r'* ]] || continue
      entry_norm="$entry"
      while [[ "$entry_norm" == *"//"* ]]; do
        entry_norm="${entry_norm//\/\//\/}"
      done
      while [[ "$entry_norm" != "/" && "$entry_norm" == */ ]]; do
        entry_norm="${entry_norm%/}"
      done
      [[ "$entry_norm" != "/" \
        && "${entry_norm}/" != *"/./"* \
        && "${entry_norm}/" != *"/../"* ]] || continue
      caller_valid=1
      case "$entry_norm" in
        */mise/shims|*/.asdf/shims|*/asdf/shims|*/.vite-plus/bin)
          deferred_shims+=("$entry_norm")
          continue
          ;;
      esac
      case ":${new_path}:" in
        *":$entry_norm:"*) ;;
        *) new_path="${new_path:+$new_path:}$entry_norm" ;;
      esac
    done
  fi
  # Only fall back to /usr/bin:/bin when caller supplied zero valid absolute PATH
  # entries, preserving explicit allowlist PATHs while preventing PATH="" (CWD)
  # or missing core tools (e.g. cat in --help). Append before deferred shims.
  if (( caller_valid == 0 )); then
    for entry in /usr/bin /bin; do
      case ":${new_path}:" in
        *":$entry:"*) ;;
        *) new_path="${new_path:+$new_path:}$entry" ;;
      esac
    done
  fi
  for entry in "${deferred_shims[@]+"${deferred_shims[@]}"}" "${home_deferred_shims[@]+"${home_deferred_shims[@]}"}"; do
    case ":${new_path}:" in
      *":$entry:"*) ;;
      *) new_path="${new_path:+$new_path:}$entry" ;;
    esac
  done
  export PATH="$new_path"
}

# Resolve an executable regular file (or symlink to one) on PATH using pure Bash.
# Rejects relative paths, CR/LF, root, '.'/'..' segments, non-executable files,
# directories, and FIFOs (without opening/hanging on FIFOs), skipping invalid
# leading entries to locate a valid executable later on PATH.
resolve_exec() {
  local name="$1" rest="${PATH:-}" d d_norm cand
  [[ -n "$name" && "$name" != */* && -n "$rest" ]] || return 1
  rest="${rest}:"
  while [[ -n "$rest" ]]; do
    d="${rest%%:*}"
    rest="${rest#*:}"
    [[ -n "$d" && "$d" == /* && "$d" != *$'\n'* && "$d" != *$'\r'* ]] || continue
    d_norm="$d"
    while [[ "$d_norm" == *"//"* ]]; do
      d_norm="${d_norm//\/\//\/}"
    done
    while [[ "$d_norm" != "/" && "$d_norm" == */ ]]; do
      d_norm="${d_norm%/}"
    done
    [[ "$d_norm" != "/" \
      && "${d_norm}/" != *"/./"* \
      && "${d_norm}/" != *"/../"* ]] || continue
    cand="$d_norm/$name"
    if [[ -f "$cand" && -x "$cand" ]]; then
      printf '%s' "$cand"
      return 0
    fi
  done
  return 1
}

READLINK_BIN=""
_init_readlink_bin() {
  READLINK_BIN=""
  if [[ -f /usr/bin/readlink && -x /usr/bin/readlink ]]; then
    READLINK_BIN="/usr/bin/readlink"
    return 0
  elif [[ -f /bin/readlink && -x /bin/readlink ]]; then
    READLINK_BIN="/bin/readlink"
    return 0
  fi
  local rest="${PATH:-}" d d_norm cand
  [[ -n "$rest" ]] || return 0
  rest="${rest}:"
  while [[ -n "$rest" ]]; do
    d="${rest%%:*}"
    rest="${rest#*:}"
    [[ -n "$d" && "$d" == /* && "$d" != *$'\n'* && "$d" != *$'\r'* ]] || continue
    d_norm="$d"
    while [[ "$d_norm" == *"//"* ]]; do
      d_norm="${d_norm//\/\//\/}"
    done
    while [[ "$d_norm" != "/" && "$d_norm" == */ ]]; do
      d_norm="${d_norm%/}"
    done
    [[ "$d_norm" != "/" \
      && "${d_norm}/" != *"/./"* \
      && "${d_norm}/" != *"/../"* ]] || continue
    case "$d_norm" in
      */mise/shims|*/.asdf/shims|*/asdf/shims|*/.vite-plus/bin) continue ;;
    esac
    cand="$d_norm/readlink"
    if [[ -f "$cand" && -x "$cand" && ! -L "$cand" ]]; then
      READLINK_BIN="$cand"
      return 0
    fi
  done
  return 0
}

is_valid_nonshim_bin() {
  local p="$1" p_norm="" resolved=""
  [[ -n "$p" && "$p" == /* && "$p" != *$'\n'* && "$p" != *$'\r'* && -f "$p" && -x "$p" ]] || return 1
  p_norm="$p"
  while [[ "$p_norm" == *"//"* ]]; do
    p_norm="${p_norm//\/\//\/}"
  done
  [[ "${p_norm}/" != *"/./"* && "${p_norm}/" != *"/../"* ]] || return 1
  case "$p_norm" in
    */mise/shims/*|*/.asdf/shims/*|*/asdf/shims/*|*/.vite-plus/bin/*) return 1 ;;
  esac
  if [[ -n "$READLINK_BIN" ]]; then
    resolved="$("$READLINK_BIN" -f -- "$p" 2>/dev/null || true)"
    [[ -n "$resolved" && "$resolved" == /* && "$resolved" != *$'\n'* && "$resolved" != *$'\r'* && -f "$resolved" && -x "$resolved" ]] || return 1
    case "$resolved" in
      */mise/shims/*|*/.asdf/shims/*|*/asdf/shims/*|*/.vite-plus/bin/*) return 1 ;;
    esac
    case "${resolved##*/}" in
      mise|asdf|vp) return 1 ;;
    esac
  else
    [[ ! -L "$p" ]] || return 1
  fi
  return 0
}

resolve_nonshim() {
  local name="$1" rest="${PATH:-}" d d_norm cand
  [[ -n "$name" && "$name" != */* && -n "$rest" ]] || return 1
  rest="${rest}:"
  while [[ -n "$rest" ]]; do
    d="${rest%%:*}"
    rest="${rest#*:}"
    [[ -n "$d" && "$d" == /* && "$d" != *$'\n'* && "$d" != *$'\r'* ]] || continue
    d_norm="$d"
    while [[ "$d_norm" == *"//"* ]]; do
      d_norm="${d_norm//\/\//\/}"
    done
    while [[ "$d_norm" != "/" && "$d_norm" == */ ]]; do
      d_norm="${d_norm%/}"
    done
    [[ "$d_norm" != "/" \
      && "${d_norm}/" != *"/./"* \
      && "${d_norm}/" != *"/../"* ]] || continue
    case "$d_norm" in
      */mise/shims|*/.asdf/shims|*/asdf/shims|*/.vite-plus/bin) continue ;;
    esac
    cand="$d_norm/$name"
    if is_valid_nonshim_bin "$cand"; then
      printf '%s' "$cand"
      return 0
    fi
  done
  return 1
}

resolve_python3() {
  PYTHON_BIN="$(resolve_nonshim python3)" \
    || die "Required non-shim tool not found on PATH: python3"
}

resolve_gitleaks() {
  resolve_nonshim gitleaks
}

mem_field_mb() {
  local key="$1" k="" v="" _rest=""
  if [[ -r /proc/meminfo ]]; then
    while IFS=$' \t' read -r k v _rest || [[ -n "$k" ]]; do
      if [[ "$k" == "${key}:" && "$v" =~ ^[0-9]+$ ]]; then
        printf '%d\n' "$((10#$v / 1024))"
        return 0
      fi
    done < /proc/meminfo
  fi
  printf '0\n'
}

# Sanitize PATH (drop relative/CWD/CR/LF entries, defer shims, guard colon/CR/LF/
# dot/'//'/symlink HOME) before invoking any external binary such as cat (in usage).
bootstrap_path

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
parse_bool_env "OMADESIGN_CI_REQUIRE_INKSCAPE" "${_saved_oma_require_inkscape:-}" env_oma_require_inkscape
unset -v -- _saved_oma_require_inkscape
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
if (( env_require_inkscape == 1 || env_oma_require_inkscape == 1 )); then REQUIRE_INKSCAPE=1; fi
if (( env_clippy_deny_warnings == 1 )); then CLIPPY_DENY_WARNINGS=1; fi
if (( CLI_FROZEN == 1 || env_cargo_offline == 1 )); then CARGO_OFFLINE=1; fi

if (( SKIP_GITLEAKS == 1 && (STRICT == 1 || REQUIRE_GITLEAKS == 1) )); then
  die "Refusing --skip-gitleaks / FLEET_CI_SKIP_GITLEAKS=1 when strict mode (--strict / FLEET_CI_STRICT=1) or FLEET_CI_REQUIRE_GITLEAKS=1 is active"
fi

# Validate explicit integer resource overrides early before creating temp dirs.
export CARGO_TERM_COLOR="${CARGO_TERM_COLOR:-never}"
export RUST_TEST_THREADS="${RUST_TEST_THREADS:-2}"
export RAYON_NUM_THREADS="${RAYON_NUM_THREADS:-2}"
require_pos_int "RUST_TEST_THREADS" "$RUST_TEST_THREADS"
require_pos_int "RAYON_NUM_THREADS" "$RAYON_NUM_THREADS"
if [[ -n "${CARGO_BUILD_JOBS:-}" ]]; then
  require_pos_int "CARGO_BUILD_JOBS" "$CARGO_BUILD_JOBS"
fi

# Unified cleanup traps initialized before creating any temporary directories.
CI_TMPDIR=""
CI_WORK=""
BASE_TMPDIR=""
CLEANUP_DONE=0
FIND_BIN=""
safe_rm_dir() {
  local d="$1"
  if [[ -n "$d" && "$d" == /* && "$d" != "/" && ! -L "$d" && -d "$d" ]]; then
    "${FIND_BIN:-/usr/bin/find}" "$d" -type d ! -perm -u+rwx -exec chmod u+rwx -- {} + 2>/dev/null || true
    rm -rf -- "$d"
  fi
}
cleanup() {
  local rc=$?
  trap '' INT TERM HUP
  set +e
  if (( CLEANUP_DONE == 1 )); then
    return "$rc"
  fi
  CLEANUP_DONE=1
  safe_rm_dir "${CI_WORK:-}"
  safe_rm_dir "${CI_TMPDIR:-}"
  return "$rc"
}
on_signal() {
  local sig_rc="$1"
  trap '' INT TERM HUP
  set +e
  cleanup
  exit "$sig_rc"
}
trap cleanup EXIT
trap 'on_signal 130' INT
trap 'on_signal 143' TERM
trap 'on_signal 129' HUP

if [[ -z "${CARGO_BUILD_JOBS:-}" ]]; then
  avail_mb="$(mem_field_mb MemAvailable)"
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

PYTHON_BIN=""
ENV_BIN=""
MKTEMP_BIN=""
DIRNAME_BIN=""
STAT_BIN=""
GIT_BIN=""
GITLEAKS_BIN=""
BASH_BIN=""
SH_BIN=""
CARGO_BIN=""
RUSTC_BIN=""
NODE_BIN=""

_init_readlink_bin
resolve_python3

if [[ -f /usr/bin/env && -x /usr/bin/env ]]; then
  ENV_BIN="/usr/bin/env"
elif [[ -f /bin/env && -x /bin/env ]]; then
  ENV_BIN="/bin/env"
elif ENV_BIN="$(resolve_nonshim env)"; then
  :
else
  die "Required tool not found on PATH: env"
fi

FIND_BIN="$(resolve_nonshim find)" || die "Required tool not found on PATH: find"
MKTEMP_BIN="$(resolve_nonshim mktemp)" || die "Required tool not found on PATH: mktemp"
DIRNAME_BIN="$(resolve_nonshim dirname)" || die "Required tool not found on PATH: dirname"
STAT_BIN="$(resolve_nonshim stat || true)"

# Validate directory paths via Python (trailing-slash, lstat('/sym/.'), '..'
# symlink-traversal, newline, writability, and ancestor-symlink safe; uses direct
# os.write(2, ...) + warnings.showwarning direct-FD-2 hook so 2>&- (EBADF) or
# broken-pipe (EPIPE) stderr never triggers CPython exit 120).
# mode=absdir: require absolute, non-'/', no '.'/'..', non-symlink existing dir, canonical != '/'.
# mode=tmpdir: require absolute, non-'/', no '.'/'..', zero symlink components anywhere, writable existing dir.
# mode=dir:    require non-empty, non-'/', no '.' or non-leading '..' symlink bypass, target non-symlink existing dir, canonical != '/'.
validate_dir_py() {
  local mode="$1" raw="$2" label="$3"
  "$PYTHON_BIN" -I -B - "$mode" "$raw" "$label" <<'PY'
import os
import stat
import sys
import warnings


def err_write(msg):
    try:
        view = memoryview(msg.encode("utf-8", "replace"))
        while view:
            n = os.write(2, view)
            if n <= 0:
                break
            view = view[n:]
    except OSError:
        pass


_orig_showwarning = warnings.showwarning


def _showwarning(message, category, filename, lineno, file=None, line=None):
    if file is None:
        err_write(warnings.formatwarning(message, category, filename, lineno, line))
    else:
        _orig_showwarning(message, category, filename, lineno, file=file, line=line)


warnings.showwarning = _showwarning


def fail(msg):
    err_write(f"ERROR [ci-local]: {msg}\n")
    sys.exit(1)


mode, raw, label = sys.argv[1], sys.argv[2], sys.argv[3]
if not raw:
    fail(f"{label} is empty")
if "\n" in raw or "\r" in raw:
    fail(f"refusing newline in {label}")

trimmed = raw.rstrip("/") or "/"
if trimmed == "/":
    fail(f"refusing root directory as {label}")

if mode == "tmpdir":
    if not os.path.isabs(trimmed):
        fail(f"{label} must be an absolute path: {raw}")
    parts = [p for p in trimmed.split("/") if p]
    if "." in parts:
        fail(f"refusing '.' component in {label}: {raw}")
    if ".." in parts:
        fail(f"refusing '..' component in {label}: {raw}")
    cur = ""
    st = None
    for part in parts:
        cur = f"{cur}/{part}"
        try:
            st = os.lstat(cur)
        except OSError as exc:
            fail(f"{label} path inaccessible ({cur}): {exc}")
        if stat.S_ISLNK(st.st_mode):
            fail(f"refusing symlinked {label} or symlink component: {raw} ({cur})")
    if st is None or not stat.S_ISDIR(st.st_mode):
        fail(f"{label} is not a directory: {raw}")
    try:
        canon = os.path.realpath(trimmed, strict=True)
    except OSError as exc:
        fail(f"failed to canonicalize {label}: {raw} ({exc})")
    norm = os.path.normpath(trimmed)
    if "\n" in canon or "\r" in canon:
        fail(f"refusing newline in canonical {label}")
    if canon != norm or canon == "/":
        fail(f"refusing {label} resolving through symlink or root: {raw} -> {canon}")
    if not os.access(canon, os.R_OK | os.W_OK | os.X_OK):
        fail(f"{label} is not readable/writable/searchable: {raw}")
    sys.stdout.write(canon)
elif mode in ("absdir", "dir"):
    parts = [p for p in trimmed.split("/") if p]
    if mode == "absdir":
        if not os.path.isabs(trimmed):
            fail(f"{label} must be an absolute path: {raw}")
        if "." in parts:
            fail(f"refusing '.' component in {label}: {raw}")
        if ".." in parts:
            fail(f"refusing '..' component in {label}: {raw}")
    else:
        if os.path.isabs(trimmed):
            if "." in parts:
                fail(f"refusing '.' component in {label}: {raw}")
            if ".." in parts:
                fail(f"refusing '..' component in {label}: {raw}")
        elif trimmed != ".":
            check_parts = parts[1:] if parts and parts[0] == "." else parts
            if "." in check_parts:
                fail(f"refusing '.' component in {label}: {raw}")
            seen_non_dotdot = False
            for part in check_parts:
                if part == "..":
                    if seen_non_dotdot:
                        fail(f"refusing '..' component in {label}: {raw}")
                else:
                    seen_non_dotdot = True
    try:
        st = os.lstat(trimmed)
    except OSError as exc:
        fail(f"{label} does not exist: {raw} ({exc})")
    if stat.S_ISLNK(st.st_mode):
        fail(f"refusing symlink {label}: {raw}")
    if not stat.S_ISDIR(st.st_mode):
        fail(f"{label} is not a directory: {raw}")
    try:
        canon = os.path.realpath(trimmed, strict=True)
    except OSError as exc:
        fail(f"failed to canonicalize {label}: {raw} ({exc})")
    if "\n" in canon or "\r" in canon or canon == "/":
        fail(f"refusing invalid canonical {label}")
    sys.stdout.write(canon)
else:
    fail(f"unknown validation mode: {mode}")
PY
}

# Guard against symlinked script or parent directory (including Bash 5.3
# BASHOPTS=bash_source_fullpath, which pre-dereferences BASH_SOURCE[0] while $0
# retains the un-dereferenced invoked path).
SCRIPT_SOURCE="${BASH_SOURCE[0]:-}"
[[ -n "$SCRIPT_SOURCE" \
  && "$SCRIPT_SOURCE" != *$'\n'* \
  && "$SCRIPT_SOURCE" != *$'\r'* \
  && "$SCRIPT_SOURCE" != */ \
  && -f "$SCRIPT_SOURCE" \
  && ! -L "$SCRIPT_SOURCE" ]] || die "Refusing missing or symlinked script path: $SCRIPT_SOURCE"
SCRIPT_PARENT="$("$DIRNAME_BIN" -- "$SCRIPT_SOURCE")"
_py_rc=0
SCRIPT_DIR="$(validate_dir_py dir "$SCRIPT_PARENT" "script directory")" || _py_rc=$?
(( _py_rc == 0 )) || exit "$_py_rc"

INVOKED_SCRIPT="${0:-}"
[[ -n "$INVOKED_SCRIPT" \
  && "$INVOKED_SCRIPT" != *$'\n'* \
  && "$INVOKED_SCRIPT" != *$'\r'* \
  && "$INVOKED_SCRIPT" != */ \
  && -f "$INVOKED_SCRIPT" \
  && ! -L "$INVOKED_SCRIPT" ]] || die "Refusing missing or symlinked invoked script path: $INVOKED_SCRIPT"
INVOKED_PARENT="$("$DIRNAME_BIN" -- "$INVOKED_SCRIPT")"
_py_rc=0
INVOKED_DIR="$(validate_dir_py dir "$INVOKED_PARENT" "invoked script directory")" || _py_rc=$?
(( _py_rc == 0 )) || exit "$_py_rc"
[[ "$INVOKED_DIR" == "$SCRIPT_DIR" ]] \
  || die "Invoked script directory ($INVOKED_DIR) does not match script directory ($SCRIPT_DIR)"

SCRIPT_REPO_PARENT="$("$DIRNAME_BIN" -- "$SCRIPT_DIR")"
_py_rc=0
SCRIPT_REPO_DIR="$(validate_dir_py dir "$SCRIPT_REPO_PARENT" "script repository directory")" || _py_rc=$?
(( _py_rc == 0 )) || exit "$_py_rc"

if [[ -n "${FLEET_CI_REPO_DIR:-}" ]]; then
  _py_rc=0
  REPO_DIR="$(validate_dir_py dir "$FLEET_CI_REPO_DIR" "FLEET_CI_REPO_DIR")" || _py_rc=$?
  (( _py_rc == 0 )) || exit "$_py_rc"
else
  REPO_DIR="$SCRIPT_REPO_DIR"
fi

_active_repo="${_OMADESIGN_CI_ACTIVE_REPO:-}"
while [[ "$_active_repo" == *"//"* ]]; do
  _active_repo="${_active_repo//\/\//\/}"
done
while [[ "$_active_repo" != "/" && "$_active_repo" == */ ]]; do
  _active_repo="${_active_repo%/}"
done
if [[ -n "$_active_repo" && "$_active_repo" == "$REPO_DIR" ]]; then
  die "Refusing nested recursive invocation on $REPO_DIR"
fi
builtin unset -v -- _active_repo
export _OMADESIGN_CI_ACTIVE_REPO="$REPO_DIR"

_py_rc=0
CANON_HOME="$(validate_dir_py absdir "${HOME:-}" "HOME")" || _py_rc=$?
(( _py_rc == 0 )) || exit "$_py_rc"

# Ensure disk-backed scratch strictly inside canonical $HOME (avoid RAM-backed /tmp
# tmpfs and satisfy Omadesign Rust tests asserting paths under /home) and outside $REPO_DIR.
# Fail closed on any invalid, symlinked, ancestor-symlinked, unwritable, or in-repo caller TMPDIR.
# Never delete caller's adopted TMPDIR (fleet-ci/run-ci.sh stores output.fifo & watchdog there).
use_caller_tmp=0
if [[ -n "${TMPDIR:-}" ]]; then
  _py_rc=0
  tmp_canon="$(validate_dir_py tmpdir "$TMPDIR" "TMPDIR")" || _py_rc=$?
  (( _py_rc == 0 )) || exit "$_py_rc"
  if [[ "$tmp_canon" == "$REPO_DIR" || "$tmp_canon" == "$REPO_DIR/"* ]]; then
    die "Refusing TMPDIR inside repository directory: $tmp_canon (repo: $REPO_DIR)"
  fi
  if [[ "$tmp_canon" == "$CANON_HOME/"* ]]; then
    tmp_fs=""
    if [[ -n "$STAT_BIN" ]]; then
      tmp_fs="$(LC_ALL=C "$STAT_BIN" -f -c '%T' -- "$tmp_canon" 2>/dev/null || true)"
    fi
    if [[ -n "$tmp_fs" && "$tmp_fs" != "tmpfs" && "$tmp_fs" != "ramfs" ]]; then
      BASE_TMPDIR="$tmp_canon"
      use_caller_tmp=1
    fi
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
  _py_rc=0
  cache_canon="$(validate_dir_py tmpdir "$cache_dir" "cache directory")" || _py_rc=$?
  (( _py_rc == 0 )) || exit "$_py_rc"
  if [[ "$cache_canon" == "$REPO_DIR" || "$cache_canon" == "$REPO_DIR/"* ]]; then
    die "Refusing cache directory inside repository directory: $cache_canon"
  fi
  old_umask="$(umask)"
  umask 077
  _mk_rc=0
  _mk_dir="$("$MKTEMP_BIN" -d -- "$cache_canon/omadesign-ci-tmp.XXXXXX")" || _mk_rc=$?
  umask "$old_umask"
  if (( _mk_rc != 0 )) \
    || [[ -z "$_mk_dir" \
    || "$_mk_dir" == *$'\n'* \
    || "$_mk_dir" == *$'\r'* \
    || "$_mk_dir" != "$cache_canon/omadesign-ci-tmp."?* \
    || "${_mk_dir#"$cache_canon/"}" == */* \
    || "$_mk_dir" == "/" \
    || ! -d "$_mk_dir" \
    || -L "$_mk_dir" ]]; then
    die "Failed to create private temporary directory"
  fi
  _py_rc=0
  _mk_canon="$(validate_dir_py tmpdir "$_mk_dir" "temporary directory")" || _py_rc=$?
  (( _py_rc == 0 )) || exit "$_py_rc"
  [[ "$_mk_canon" == "$_mk_dir" ]] || die "Failed to validate private temporary directory: $_mk_dir"
  if [[ "$_mk_dir" == "$REPO_DIR" || "$_mk_dir" == "$REPO_DIR/"* || "$REPO_DIR" == "$_mk_dir/"* ]]; then
    die "Refusing TMPDIR overlapping repository directory: $_mk_dir (repo: $REPO_DIR)"
  fi
  CI_TMPDIR="$_mk_dir"
  builtin unset -v -- _mk_dir _mk_rc _mk_canon _py_rc
  BASE_TMPDIR="$CI_TMPDIR"
fi
if [[ "$BASE_TMPDIR" == "$REPO_DIR" || "$BASE_TMPDIR" == "$REPO_DIR/"* ]]; then
  die "Refusing TMPDIR inside repository directory: $BASE_TMPDIR (repo: $REPO_DIR)"
fi

old_umask="$(umask)"
umask 077
_mk_rc=0
_mk_dir="$("$MKTEMP_BIN" -d -- "$BASE_TMPDIR/omadesign-ci-work.XXXXXX")" || _mk_rc=$?
if (( _mk_rc != 0 )) \
  || [[ -z "$_mk_dir" \
  || "$_mk_dir" == *$'\n'* \
  || "$_mk_dir" == *$'\r'* \
  || "$_mk_dir" != "$BASE_TMPDIR/omadesign-ci-work."?* \
  || "${_mk_dir#"$BASE_TMPDIR/"}" == */* \
  || "$_mk_dir" == "/" \
  || ! -d "$_mk_dir" \
  || -L "$_mk_dir" ]]; then
  umask "$old_umask"
  die "Failed to create private CI work directory"
fi
_py_rc=0
_mk_canon="$(validate_dir_py tmpdir "$_mk_dir" "CI work directory")" || _py_rc=$?
if (( _py_rc != 0 )); then
  umask "$old_umask"
  exit "$_py_rc"
fi
if [[ "$_mk_canon" != "$_mk_dir" ]]; then
  umask "$old_umask"
  die "Failed to validate private CI work directory: $_mk_dir"
fi
if [[ "$_mk_dir" == "$REPO_DIR" || "$_mk_dir" == "$REPO_DIR/"* || "$REPO_DIR" == "$_mk_dir/"* ]]; then
  umask "$old_umask"
  die "Refusing CI work directory overlapping repository directory: $_mk_dir (repo: $REPO_DIR)"
fi
CI_WORK="$_mk_dir"
builtin unset -v -- _mk_dir _mk_rc _mk_canon _py_rc
mkdir -p -m 700 -- \
  "$CI_WORK/tmp" \
  "$CI_WORK/wt-scan" \
  "$CI_WORK/xdg/cache" \
  "$CI_WORK/xdg/state" \
  "$CI_WORK/xdg/config" \
  "$CI_WORK/xdg/data" \
  "$CI_WORK/xdg/runtime"
EMPTY_IGNORE="$CI_WORK/empty.gitleaksignore"
: > "$EMPTY_IGNORE"
chmod 600 -- "$EMPTY_IGNORE"
umask "$old_umask"

# Isolate child TMPDIR and XDG directories as disjoint siblings under $CI_WORK so CI
# never pollutes caller's adopted TMPDIR, ~/.local/share/omadesign, ~/.config, or live sockets.
export TMPDIR="$CI_WORK/tmp"
export TMP="$CI_WORK/tmp"
export TEMP="$CI_WORK/tmp"
export XDG_CACHE_HOME="$CI_WORK/xdg/cache"
export XDG_STATE_HOME="$CI_WORK/xdg/state"
export XDG_CONFIG_HOME="$CI_WORK/xdg/config"
export XDG_DATA_HOME="$CI_WORK/xdg/data"
export XDG_RUNTIME_DIR="$CI_WORK/xdg/runtime"

cd -- "$REPO_DIR"
[[ -f Cargo.toml && ! -L Cargo.toml ]] || die "Cargo.toml missing or symlink in $REPO_DIR"
[[ -d scripts && ! -L scripts ]] || die "scripts directory missing or symlink in $REPO_DIR"

if [[ -L "$REPO_DIR/.test-scratch" ]]; then
  die "Refusing symlinked .test-scratch directory: $REPO_DIR/.test-scratch"
fi
if [[ -e "$REPO_DIR/.test-scratch" && ! -d "$REPO_DIR/.test-scratch" ]]; then
  die ".test-scratch exists and is not a directory: $REPO_DIR/.test-scratch"
fi
mkdir -p -- "$REPO_DIR/.test-scratch"

# Single shared prune expression used by override preflight, git special-file discovery,
# and non-git tree enumeration so heavy output dirs are never walked.
declare -a FIND_PRUNE_ARGS=(
  '(' -type d '('
    -name '.git' -o -name 'node_modules' -o -name '.next' -o -name '.turbo' -o -name '.venv'
    -o -path './target' -o -path './dist' -o -path './.artifacts' -o -path './artifacts'
    -o -path './.worktrees' -o -path './.qa-runs' -o -path './.test-scratch' -o -path './.cache'
    -o -path './.vite' -o -path './.tmp-brush' -o -path './.t' -o -path './profiles'
    -o -path './.fallow' -o -path './.vercel' -o -path './.convex'
    -o -path './remotion/out' -o -path './site/dist' -o -path './site/.output'
    -o -path './site/.vercel' -o -path './site/.vinxi' -o -path './site/.nitro'
    -o -path './site/.wrangler' -o -path './site/.pages' -o -path './site/.pages-build'
  ')' -prune ')'
)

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
  GIT_BIN=""
  if [[ -e "$REPO_DIR/.git" || -L "$REPO_DIR/.git" ]]; then
    [[ ! -L "$REPO_DIR/.git" ]] || die "Refusing symlinked .git in repository root: $REPO_DIR/.git"
    [[ -d "$REPO_DIR/.git" || -f "$REPO_DIR/.git" ]] || die "Refusing non-regular/non-directory .git in repository root: $REPO_DIR/.git"
    GIT_BIN="$(resolve_nonshim git)" || die "Repository contains .git but git is not found on PATH"
    local git_top canon_top _py_rc=0
    git_top="$("$GIT_BIN" rev-parse --show-toplevel)" || die "Failed to inspect git repository at $REPO_DIR"
    canon_top="$(validate_dir_py dir "$git_top" "git toplevel")" || _py_rc=$?
    (( _py_rc == 0 )) || exit "$_py_rc"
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
  "$FIND_BIN" . "${FIND_PRUNE_ARGS[@]}" \
    -o \( -name '.gitleaks.toml' -o -name '.gitleaksignore' \) -print0 > "$nested_file" \
    || die "find failed while checking gitleaks overrides"
  if [[ -s "$nested_file" ]]; then
    printf 'ERROR [ci-local]: Unexpected gitleaks override file in repository:\n' >&2 || true
    local _ov=""
    while IFS= read -r -d '' _ov || [[ -n "$_ov" ]]; do
      printf '%s\n' "$_ov" >&2 || true
    done < "$nested_file"
    return 1
  fi

  # Also reject any git-tracked or staged override file (even if deleted from the
  # working tree or located under a pruned directory). Fails closed on unsafe .git.
  detect_git_repo
  if (( IN_GIT_REPO == 1 )); then
    local tracked_list="$CI_WORK/tracked-files.nul"
    "$GIT_BIN" ls-files -z > "$tracked_list" \
      || die "git ls-files -z failed while checking gitleaks overrides"
    local -a bad_tracked=()
    local rel=""
    while IFS= read -r -d '' rel || [[ -n "$rel" ]]; do
      [[ -n "$rel" ]] || continue
      case "/$rel/" in
        */.gitleaks.toml/*|*/.gitleaksignore/*)
          bad_tracked+=("$rel")
          ;;
      esac
    done < "$tracked_list"
    if (( ${#bad_tracked[@]} > 0 )); then
      printf 'ERROR [ci-local]: Unexpected tracked gitleaks override file in git index:\n' >&2 || true
      local item=""
      for item in "${bad_tracked[@]}"; do
        printf '  %s\n' "$item" >&2 || true
      done
      return 1
    fi
  fi

  printf 'No gitleaks override files found.\n'
}

# Stage working-tree or non-git files into $CI_WORK/wt-scan using strict dual-dir_fd
# + O_NOFOLLOW + O_NONBLOCK traversal on BOTH source and destination, failing closed
# on ALL symlinks (leaf, broken, ancestor), FIFOs/non-regular files, '..' traversal,
# absolute paths, symlink escapes, and inode swaps. Uses direct os.write(2, ...) +
# warnings.showwarning direct-FD-2 hook so 2>&- (EBADF) or broken-pipe (EPIPE)
# stderr never triggers CPython exit 120.
copy_for_scan_batch() {
  local mode="$1"
  local tracked_list="$2"
  local untracked_list="$3"
  "$PYTHON_BIN" -I -B - "$mode" "$REPO_DIR" "$CI_WORK/wt-scan" "$tracked_list" "$untracked_list" <<'PY'
import hashlib
import os
import shutil
import stat
import sys
import warnings


def err_write(msg):
    try:
        view = memoryview(msg.encode("utf-8", "replace"))
        while view:
            n = os.write(2, view)
            if n <= 0:
                break
            view = view[n:]
    except OSError:
        pass


_orig_showwarning = warnings.showwarning


def _showwarning(message, category, filename, lineno, file=None, line=None):
    if file is None:
        err_write(warnings.formatwarning(message, category, filename, lineno, line))
    else:
        _orig_showwarning(message, category, filename, lineno, file=file, line=line)


warnings.showwarning = _showwarning


def fail(msg):
    err_write(f"ERROR [ci-local]: {msg}\n")
    sys.exit(1)


if not (hasattr(os, "O_NOFOLLOW") and hasattr(os, "O_DIRECTORY") and hasattr(os, "O_NONBLOCK")):
    fail("os.O_NOFOLLOW/O_DIRECTORY/O_NONBLOCK are required for safe secret-scan staging")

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

# In non-git mode only, skip pinned binary/upstream assets ONLY if their streaming
# SHA-256 matches the exact pinned digest (never skipping tampered copies), and skip
# large (>= 1 MiB) unambiguous binary media assets ONLY when magic header bytes match
# their extension (never skipping plaintext masquerading with a binary extension, and
# never skipping .oma JSON documents or .safetensors JSON headers).
# Note: vendor/libraw/LibRaw-0.22.2.tar.gz is pinned because upstream
# LibRaw-0.22.2/Changelog.txt:973 (`LIBRAW_WIN32_DLLDEFS`) triggers a false-positive
# generic-api-key match under gitleaks --max-archive-depth 2.
pinned_sha256_assets = {
    "assets/models/u2netp.onnx": "309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8",
    "assets/models/realesr-general-x4v3.onnx": "74b0bf4bdad2868e256ef722980586b7ff1a8b2c9ba0b8e526498cd28acf5b80",
    "vendor/libraw/LibRaw-0.22.2.tar.gz": "de86b035655accff8d4010f1a221fdf50d353cb7b1422ba26f14a0db92612cfa",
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


def read_exact_head(fd, max_bytes=32, rel=""):
    chunks = []
    remaining = max_bytes
    while remaining > 0:
        try:
            chunk = os.read(fd, remaining)
        except OSError as exc:
            fail(f"failed to read header during secret scan ({rel}): {exc}")
        if not chunk:
            break
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_nul_paths(path):
    if not path:
        return []
    try:
        with open(path, "rb") as f:
            raw = f.read()
    except OSError as exc:
        fail(f"failed to read secret-scan path list ({path}): {exc}")
    out = []
    for item in raw.split(b"\0"):
        if not item:
            continue
        rel = os.fsdecode(item)
        if rel.startswith("./"):
            rel = rel[2:]
        if not rel:
            fail("refusing empty relative path during secret scan")
        out.append(rel)
    return out


def is_heavy_untracked(parts):
    if len(parts) > 1 and parts[0] in heavy_top_dirs:
        return True
    if len(parts) > 2 and (parts[0], parts[1]) in heavy_two_level_dirs:
        return True
    return any(p in heavy_nested_dirs for p in parts[:-1])


dir_flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | getattr(os, "O_CLOEXEC", 0)
leaf_flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | getattr(os, "O_CLOEXEC", 0)
dst_flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | getattr(os, "O_CLOEXEC", 0)


def stage_one(root_fd, scan_root_fd, rel):
    if not rel or rel.startswith("/") or rel == ".":
        fail(f"refusing unsafe relative path during secret scan: {rel}")
    parts = rel.split("/")
    if any(p in ("", ".", "..") for p in parts):
        fail(f"refusing unsafe path component during secret scan: {rel}")
    if any(p in override_names for p in parts):
        fail(f"refusing gitleaks override file during secret scan: {rel}")

    cur_fd = root_fd
    dst_cur_fd = scan_root_fd
    leaf_fd = -1
    dst_fd = -1
    try:
        for comp in parts[:-1]:
            try:
                next_fd = os.open(comp, dir_flags, dir_fd=cur_fd)
            except OSError as exc:
                fail(f"refusing unsafe or symlinked directory component '{comp}' in {rel}: {exc}")
            if cur_fd != root_fd:
                os.close(cur_fd)
            cur_fd = next_fd

        try:
            leaf_fd = os.open(parts[-1], leaf_flags, dir_fd=cur_fd)
        except OSError as exc:
            fail(f"refusing symlink or unreadable file during secret scan: {rel} ({exc})")

        try:
            st_fd = os.fstat(leaf_fd)
        except OSError as exc:
            fail(f"failed to stat opened file during secret scan: {rel} ({exc})")
        if not stat.S_ISREG(st_fd.st_mode):
            fail(f"refusing non-regular file during secret scan: {rel}")

        full = os.path.join(repo_dir, *parts)
        try:
            canon = os.path.realpath(full, strict=True)
            st_canon = os.lstat(canon)
        except OSError as exc:
            fail(f"failed to canonicalize file during secret scan: {rel} ({exc})")
        if canon != os.path.normpath(full) or not canon.startswith(repo_prefix):
            fail(f"refusing file resolving outside repo or via symlink: {rel} -> {canon}")
        if (st_fd.st_dev, st_fd.st_ino) != (st_canon.st_dev, st_canon.st_ino):
            fail(f"refusing file whose inode changed during secret scan: {rel}")

        # In non-git mode, verify large media magic before creating destination dirs.
        head = b""
        ext = os.path.splitext(parts[-1])[1].lower()
        if mode == "nongit" and ext in media_exts and st_fd.st_size >= media_min_bytes:
            head = read_exact_head(leaf_fd, 32, rel)
            if matches_media_magic(ext, head):
                return False

        for comp in parts[:-1]:
            try:
                os.mkdir(comp, 0o700, dir_fd=dst_cur_fd)
            except FileExistsError:
                pass
            except OSError as exc:
                fail(f"failed to create staging directory '{comp}' for {rel}: {exc}")
            try:
                next_dst_fd = os.open(comp, dir_flags, dir_fd=dst_cur_fd)
            except OSError as exc:
                fail(f"failed to open staging directory '{comp}' for {rel}: {exc}")
            if dst_cur_fd != scan_root_fd:
                os.close(dst_cur_fd)
            dst_cur_fd = next_dst_fd

        try:
            dst_fd = os.open(parts[-1], dst_flags, 0o600, dir_fd=dst_cur_fd)
        except OSError as exc:
            fail(f"failed to create staged file for secret scan: {rel} ({exc})")
        pinned_hash = pinned_sha256_assets.get(rel) if mode == "nongit" else None
        if pinned_hash is not None:
            hasher = hashlib.sha256()
            try:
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
            except OSError as exc:
                fail(f"failed to stage pinned asset during secret scan: {rel} ({exc})")
            if hasher.hexdigest() == pinned_hash:
                try:
                    os.unlink(parts[-1], dir_fd=dst_cur_fd)
                except OSError as exc:
                    fail(f"failed to unlink verified pinned asset during secret scan: {rel} ({exc})")
                return False
            return True

        try:
            with os.fdopen(leaf_fd, "rb", closefd=True) as src:
                leaf_fd = -1
                with os.fdopen(dst_fd, "wb", closefd=True) as dst:
                    dst_fd = -1
                    if head:
                        dst.write(head)
                    shutil.copyfileobj(src, dst, length=1024 * 1024)
        except OSError as exc:
            fail(f"failed to copy file during secret scan: {rel} ({exc})")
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


root_fd = -1
scan_root_fd = -1
try:
    try:
        root_fd = os.open(repo_dir, dir_flags)
    except OSError as exc:
        fail(f"failed to open repository root for secret scan ({repo_dir}): {exc}")
    try:
        scan_root_fd = os.open(scan_dir, dir_flags)
    except OSError as exc:
        fail(f"failed to open staging root for secret scan ({scan_dir}): {exc}")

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
    if scan_root_fd >= 0:
        os.close(scan_root_fd)
    if root_fd >= 0:
        os.close(root_fd)

sys.stdout.write(str(copied))
PY
}

run_gitleaks_git() {
  [[ -n "$GIT_BIN" && "$GIT_BIN" == /*/* ]] || die "Invalid GIT_BIN path: $GIT_BIN"
  local git_dir="${GIT_BIN%/*}"
  "$ENV_BIN" -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
    PATH="${git_dir}${PATH:+:$PATH}" \
    TMPDIR="$CI_WORK/tmp" TMP="$CI_WORK/tmp" TEMP="$CI_WORK/tmp" \
    "$GITLEAKS_BIN" git --no-banner --no-color --redact --ignore-gitleaks-allow \
    --gitleaks-ignore-path "$EMPTY_IGNORE" "$@"
}

run_gitleaks_dir() {
  "$ENV_BIN" -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML \
    TMPDIR="$CI_WORK/tmp" TMP="$CI_WORK/tmp" TEMP="$CI_WORK/tmp" \
    "$GITLEAKS_BIN" dir --max-archive-depth 2 --no-banner --no-color --redact \
    --ignore-gitleaks-allow --gitleaks-ignore-path "$EMPTY_IGNORE" "$@"
}

run_gitleaks_scan() {
  detect_git_repo
  [[ ! -L "$CI_WORK/wt-scan" ]] || die "Refusing symlinked secret-scan staging directory: $CI_WORK/wt-scan"
  safe_rm_dir "$CI_WORK/wt-scan"
  mkdir -p -m 700 -- "$CI_WORK/wt-scan"

  local scans_run=0
  local copied=0
  local _py_rc=0
  if (( IN_GIT_REPO == 1 )); then
    local staged_rc=0
    "$GIT_BIN" diff --cached --quiet -- || staged_rc=$?
    if (( staged_rc == 1 )); then
      printf 'Scanning staged changes with gitleaks...\n'
      run_gitleaks_git --staged
      scans_run=$((scans_run + 1))
    elif (( staged_rc > 1 )); then
      die "git diff --cached --quiet failed with exit code $staged_rc"
    fi

    if "$GIT_BIN" rev-parse --verify HEAD >/dev/null 2>&1; then
      local remotes
      remotes="$("$GIT_BIN" remote)" || die "git remote failed during gitleaks scan"
      if [[ -n "$remotes" ]]; then
        printf 'Scanning HEAD commit with gitleaks...\n'
        run_gitleaks_git --log-opts="-n 1"
        scans_run=$((scans_run + 1))

        local unpushed
        unpushed="$("$GIT_BIN" rev-list HEAD --not --remotes)" || die "git rev-list HEAD --not --remotes failed"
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
    # break CI; force-added/staged/tracked files are scanned above/below, special
    # files (FIFOs/sockets/devices) are enumerated explicitly so they fail closed
    # via O_NONBLOCK + S_ISREG, and non-git mode scans all files in the tree.
    local wt_tracked="$CI_WORK/wt-tracked.nul"
    local wt_untracked="$CI_WORK/wt-untracked.nul"
    "$GIT_BIN" diff --no-renames -z --name-only --diff-filter=d > "$wt_tracked" \
      || die "git diff failed while enumerating working-tree files"
    "$GIT_BIN" ls-files -z --others --exclude-standard > "$wt_untracked" \
      || die "git ls-files -z --others failed while enumerating untracked files"
    "$FIND_BIN" . "${FIND_PRUNE_ARGS[@]}" \
      -o \( ! -type d ! -type f ! -type l \) -print0 >> "$wt_untracked" \
      || die "find failed while enumerating special working-tree files"

    if [[ -s "$wt_tracked" || -s "$wt_untracked" ]]; then
      _py_rc=0
      copied="$(copy_for_scan_batch git "$wt_tracked" "$wt_untracked")" || _py_rc=$?
      (( _py_rc == 0 )) || exit "$_py_rc"
      [[ "$copied" =~ ^[0-9]+$ ]] || die "Unexpected secret-scan staged file count: $copied"
    else
      copied=0
    fi
    if (( copied > 0 )); then
      printf 'Scanning %d unstaged/untracked working-tree file(s) with gitleaks dir...\n' "$copied"
      run_gitleaks_dir -- "$CI_WORK/wt-scan"
      scans_run=$((scans_run + 1))
    fi

    (( scans_run > 0 )) || die "No commits, staged changes, or working-tree files were scanned by gitleaks in $REPO_DIR"
  else
    local nongit_files="$CI_WORK/nongit-files.nul"
    "$FIND_BIN" . "${FIND_PRUNE_ARGS[@]}" \
      -o \( ! -type d \) -print0 > "$nongit_files" \
      || die "find failed while enumerating non-git files"

    _py_rc=0
    copied="$(copy_for_scan_batch nongit "" "$nongit_files")" || _py_rc=$?
    (( _py_rc == 0 )) || exit "$_py_rc"
    [[ "$copied" =~ ^[0-9]+$ ]] || die "Unexpected secret-scan staged file count: $copied"
    (( copied > 0 )) || die "No files found to scan in non-git directory $REPO_DIR"
    printf 'Scanning %d non-git file(s) with gitleaks dir...\n' "$copied"
    run_gitleaks_dir -- "$CI_WORK/wt-scan"
  fi
}

# Stage 0: Fail-fast gitleaks preflight BEFORE heavy Cargo stages (override check
# first so rogue .gitleaks.toml/.gitleaksignore files fail even if gitleaks is absent).
if (( SKIP_GITLEAKS == 0 )); then
  run_stage "gitleaks override preflight" check_no_gitleaks_overrides
  GITLEAKS_BIN="$(resolve_gitleaks)" \
    || die "gitleaks is required on PATH (pass --skip-gitleaks or FLEET_CI_SKIP_GITLEAKS=1 outside strict mode to bypass)"
  detect_git_repo
else
  warn "Skipping gitleaks secret scan (--skip-gitleaks / FLEET_CI_SKIP_GITLEAKS=1)"
fi

BASH_BIN="$(resolve_nonshim bash)" || die "Required tool not found on PATH: bash"
SH_BIN="$(resolve_nonshim sh)" || die "Required tool not found on PATH: sh"
CARGO_BIN="$(resolve_nonshim cargo)" || die "Required tool not found on PATH: cargo"
RUSTC_BIN="$(resolve_nonshim rustc)" || die "Required tool not found on PATH: rustc"
NODE_BIN="$(resolve_nonshim node)" || die "Required tool not found on PATH: node"
"$CARGO_BIN" clippy --version >/dev/null 2>&1 || die "clippy component not available (cargo clippy --version failed)"

declare -a cargo_lock_args=(--locked)
if (( CARGO_OFFLINE == 1 )); then
  cargo_lock_args=(--frozen)
fi

declare -a clippy_tail=()
if (( CLIPPY_DENY_WARNINGS == 1 )); then
  clippy_tail=(-- -D warnings)
fi

printf '[ci-local] repo=%s cargo=%s node=%s jobs=%s test_threads=%s rayon=%s lock=%s strict=%d gitleaks=%d require_inkscape=%d clippy_deny=%d tmpdir=%s mem_avail=%sMB swap_free=%sMB\n' \
  "$REPO_DIR" "$("$CARGO_BIN" --version)" "$("$NODE_BIN" --version)" \
  "$CARGO_BUILD_JOBS" "$RUST_TEST_THREADS" "$RAYON_NUM_THREADS" \
  "${cargo_lock_args[*]}" "$STRICT" "$((1 - SKIP_GITLEAKS))" \
  "$REQUIRE_INKSCAPE" "$CLIPPY_DENY_WARNINGS" "$TMPDIR" \
  "$(mem_field_mb MemAvailable)" "$(mem_field_mb SwapFree)"

# Stage 1: Shell syntax checks on CI, linker, and release entrypoints.
check_shell_syntax() {
  local s
  local -a bash_scripts=(
    scripts/ci-local.sh
    scripts/zig-cc
    scripts/zig-cc-aarch64
    scripts/zig-cxx-aarch64
    scripts/zig-cc-x86_64
    scripts/zig-cxx-x86_64
    scripts/zig-ar
    scripts/zig-ranlib
  )
  local -a sh_scripts=(
    scripts/aarch64-lld-cc
    scripts/release.sh
    scripts/prepare-ml-runtime.sh
    scripts/package-installer.sh
  )
  for s in "${bash_scripts[@]}"; do
    [[ -f "$s" && ! -L "$s" ]] || die "Missing or symlinked bash script: $s"
    "$BASH_BIN" -n -- "$s"
  done
  for s in "${sh_scripts[@]}"; do
    [[ -f "$s" && ! -L "$s" ]] || die "Missing or symlinked sh script: $s"
    "$SH_BIN" -n -- "$s"
  done
}
run_stage "shell syntax check" check_shell_syntax

# Stage 1b: Fail-fast workspace coverage verification (both test execution and
# strict Clippy classification must account for 100% of workspace members with
# zero omissions, extras, or duplicates).
FFI_CRATES=(omadesign-lcms omadesign-libraw)
DOMAIN_CRATES=(
  omadesign-core
  omadesign-scene3d
  omadesign-ml
  omadesign-engine
  omadesign-plugins
  omadesign-clipboard
  omadesign-content
)
CLIPPY_OTHER_CRATES=(omadesign-affinity omadesign)
SMALL_CRATES=(omadesign-core omadesign-scene3d omadesign-ml omadesign-affinity)
HEAVY_CRATES=(omadesign-engine omadesign-plugins omadesign-clipboard omadesign-content omadesign)

verify_workspace_coverage() {
  local -a test_scheduled=("${FFI_CRATES[@]}" "${SMALL_CRATES[@]}" "${HEAVY_CRATES[@]}")
  local -a clippy_scheduled=("${FFI_CRATES[@]}" "${DOMAIN_CRATES[@]}" "${CLIPPY_OTHER_CRATES[@]}")
  "$CARGO_BIN" metadata "${cargo_lock_args[@]}" --no-deps --format-version 1 \
    | "$NODE_BIN" -e '
const fs = require("node:fs");
const args = process.argv.slice(1);
const sepIdx = args.indexOf("::");
if (sepIdx <= 0 || sepIdx !== args.lastIndexOf("::") || sepIdx === args.length - 1) {
  console.error("Invalid workspace coverage separator arguments:", args);
  process.exit(1);
}
const testList = args.slice(0, sepIdx);
const clippyList = args.slice(sepIdx + 1);
const meta = JSON.parse(fs.readFileSync(0, "utf8"));
const actual = new Set(
  meta.packages
    .filter(p => meta.workspace_members.includes(p.id))
    .map(p => p.name)
);
const checkCoverage = (label, raw) => {
  const seen = new Set();
  const duplicates = [];
  for (const n of raw) {
    if (seen.has(n)) duplicates.push(n);
    seen.add(n);
  }
  const missing = [...actual].filter(n => !seen.has(n)).sort();
  const extra = [...seen].filter(n => !actual.has(n)).sort();
  if (missing.length || extra.length || duplicates.length) {
    console.error(`${label}:`, {
      missing,
      extra,
      duplicates: [...new Set(duplicates)].sort(),
    });
    return false;
  }
  return true;
};
const okTest = checkCoverage("Workspace crate test coverage drift", testList);
const okClippy = checkCoverage("Workspace crate strict-clippy coverage drift", clippyList);
if (!okTest || !okClippy) {
  process.exit(1);
}
console.log(`Verified 100% workspace coverage (${actual.size} crates): ${[...actual].sort().join(", ")}`);
' -- "${test_scheduled[@]}" "::" "${clippy_scheduled[@]}"
}
run_stage "verify workspace crate coverage" verify_workspace_coverage

# Stage 2a: Workspace lib + main binary Clippy (enforces workspace forbid(unsafe_code),
# deny(undocumented_unsafe_blocks), and FFI crate deny(clippy::all) without heavy QA bins).
clippy_stage_label="cargo clippy (${cargo_lock_args[*]} --workspace --lib --bin omadesign"
if (( ${#clippy_tail[@]} > 0 )); then
  clippy_stage_label="${clippy_stage_label} ${clippy_tail[*]}"
fi
clippy_stage_label="${clippy_stage_label})"
run_stage "$clippy_stage_label" \
  "$CARGO_BIN" clippy "${cargo_lock_args[@]}" --workspace --lib --bin omadesign ${clippy_tail[@]+"${clippy_tail[@]}"}

# Stage 2b: Unconditional, zero-thrash fail-closed Clippy warning gate across all 7
# pure-Rust domain crates (--lib --tests). Runs right after Stage 2a with identical
# CLIPPY_ARGS (${clippy_tail}) so omadesign-libraw/omadesign-lcms build.rs hashes
# never flip, while unifying omadesign-core/test-support and omadesign-affinity/synth
# into disjoint artifact hashes from Stage 2a (default-feature omadesign-core warnings
# are gated under FLEET_CI_CLIPPY_DENY_WARNINGS=1). Capped to CARGO_BUILD_JOBS=1 so
# omadesign-engine --lib and --tests never run two 127k-LOC clippy-driver processes
# concurrently under fleet-ci MemoryMax=3200M.
declare -a domain_pkg_args=()
for crate in "${DOMAIN_CRATES[@]}"; do
  domain_pkg_args+=(-p "$crate")
done

run_domain_clippy_gate() {
  local json_out="$CI_WORK/domain-clippy.jsonl"
  : > "$json_out"
  local cargo_rc=0
  CARGO_BUILD_JOBS=1 "$CARGO_BIN" clippy "${cargo_lock_args[@]}" \
    "${domain_pkg_args[@]}" --lib --tests --message-format=json \
    ${clippy_tail[@]+"${clippy_tail[@]}"} > "$json_out" || cargo_rc=$?
  "$NODE_BIN" -e '
const fs = require("node:fs");
process.stderr.on("error", () => {});
const errWrite = (s) => {
  try {
    process.stderr.write(s);
  } catch {}
};
const [jsonPath, rcRaw, ...domainCrates] = process.argv.slice(1);
const cargoRc = Number(rcRaw);
const domainSet = new Set(domainCrates);

function parsePackageName(pkgId) {
  if (typeof pkgId !== "string" || !pkgId.trim()) return null;
  const trimmed = pkgId.trim();
  const hashIdx = trimmed.indexOf("#");
  if (hashIdx !== -1) {
    const frag = trimmed.slice(hashIdx + 1);
    const atIdx = frag.indexOf("@");
    if (atIdx > 0) {
      return frag.slice(0, atIdx);
    }
    const beforeHash = trimmed.slice(0, hashIdx).replace(/\/+$/, "");
    const slashIdx = beforeHash.lastIndexOf("/");
    if (slashIdx !== -1 && slashIdx + 1 < beforeHash.length) {
      try {
        return decodeURIComponent(beforeHash.slice(slashIdx + 1));
      } catch {
        return null;
      }
    }
    return null;
  }
  const spaceIdx = trimmed.indexOf(" ");
  if (spaceIdx > 0) {
    return trimmed.slice(0, spaceIdx);
  }
  return null;
}

const raw = fs.readFileSync(jsonPath, "utf8");
const lines = raw.split(/\r?\n/).filter(l => l.trim().length > 0);
let sawBuildFinished = false;
let buildSucceeded = false;
let violations = 0;

for (let idx = 0; idx < lines.length; idx++) {
  let obj;
  try {
    obj = JSON.parse(lines[idx]);
  } catch (err) {
    console.error(`Malformed JSON line ${idx + 1} from cargo clippy: ${err.message}`);
    process.exit(1);
  }
  if (!obj || typeof obj !== "object" || Array.isArray(obj)) {
    console.error(`Non-object JSON line ${idx + 1} from cargo clippy`);
    process.exit(1);
  }
  if (obj.reason === "build-finished") {
    sawBuildFinished = true;
    buildSucceeded = obj.success === true;
    continue;
  }
  if (obj.reason !== "compiler-message") continue;
  const msg = obj.message || {};
  const level = typeof msg.level === "string" ? msg.level : "";
  const rendered = typeof msg.rendered === "string" && msg.rendered.length > 0
    ? msg.rendered
    : `${level || "diagnostic"}: ${msg.message || "(no message)"}\n`;
  if (level === "error" || level.startsWith("error")) {
    errWrite(rendered);
    violations++;
    continue;
  }
  if (level === "warning") {
    const pkgName = parsePackageName(obj.package_id);
    if (!pkgName) {
      console.error(`Unparseable package_id on compiler warning: ${JSON.stringify(obj.package_id)}`);
      errWrite(rendered);
      violations++;
      continue;
    }
    if (domainSet.has(pkgName)) {
      errWrite(rendered);
      violations++;
    }
  }
}

if (cargoRc !== 0) {
  console.error(`Domain-crate cargo clippy exited with code ${cargoRc}`);
  process.exit(cargoRc);
}
if (!sawBuildFinished || !buildSucceeded) {
  console.error(`Domain-crate cargo clippy did not emit build-finished success=true (sawBuildFinished=${sawBuildFinished}, buildSucceeded=${buildSucceeded})`);
  process.exit(1);
}
if (violations > 0) {
  console.error(`Fail-closed domain-crate Clippy gate failed: ${violations} warning/error diagnostic(s) in pure-Rust domain crates`);
  process.exit(1);
}
console.log(`Domain-crate strict Clippy gate OK (${domainCrates.length} crates, 0 warnings)`);
' -- "$json_out" "$cargo_rc" "${DOMAIN_CRATES[@]}"
}
run_stage "cargo clippy pure-Rust domain crates (${DOMAIN_CRATES[*]} --lib --tests, fail-closed 0 warnings)" \
  run_domain_clippy_gate

# Stage 2c: Unconditional strict Clippy on FFI bridge test targets (--tests builds only
# the disjoint test-lib unit, covering library + #[cfg(test)] unsafe blocks with zero
# invalidation of the downstream lib clippy cache).
run_stage "cargo clippy native FFI tests (${FFI_CRATES[*]} --tests -- -D warnings)" \
  "$CARGO_BIN" clippy "${cargo_lock_args[@]}" -p omadesign-lcms -p omadesign-libraw --tests -- -D warnings

# Stage 3: Native FFI bridge soundness tests (Little CMS + LibRaw).
run_stage "cargo test native FFI (${FFI_CRATES[*]})" \
  "$CARGO_BIN" test "${cargo_lock_args[@]}" -p omadesign-lcms -p omadesign-libraw --lib -- \
    --test-threads="$RUST_TEST_THREADS"

# Stage 4: Workspace lib tests, serialized per heavy crate so at most one
# multi-hundred-MB GNU ld link runs at a time under fleet-ci MemoryMax=3200M.
run_stage "cargo test small crates (${SMALL_CRATES[*]})" \
  "$CARGO_BIN" test "${cargo_lock_args[@]}" \
    -p omadesign-core -p omadesign-scene3d -p omadesign-ml -p omadesign-affinity \
    --lib -- --test-threads="$RUST_TEST_THREADS"

INKSCAPE_SKIP_TEST="text::svg_type::tests::svg_type_independent_appearance_and_editable_export"
declare -a engine_test_extra=()
if ! resolve_nonshim inkscape >/dev/null || ! resolve_nonshim rsvg-convert >/dev/null; then
  if (( REQUIRE_INKSCAPE == 1 )); then
    die "inkscape and rsvg-convert are required for $INKSCAPE_SKIP_TEST (FLEET_CI_REQUIRE_INKSCAPE=1 / OMADESIGN_CI_REQUIRE_INKSCAPE=1)"
  fi
  warn "inkscape or rsvg-convert not installed; skipping $INKSCAPE_SKIP_TEST"
  engine_test_extra=(--skip "$INKSCAPE_SKIP_TEST")
fi

for crate in "${HEAVY_CRATES[@]}"; do
  if [[ "$crate" == "omadesign-engine" && "${#engine_test_extra[@]}" -gt 0 ]]; then
    run_stage "cargo test -p $crate --lib (skipping inkscape test)" \
      "$CARGO_BIN" test "${cargo_lock_args[@]}" -p "$crate" --lib -- \
        --test-threads="$RUST_TEST_THREADS" "${engine_test_extra[@]}"
  else
    run_stage "cargo test -p $crate --lib" \
      "$CARGO_BIN" test "${cargo_lock_args[@]}" -p "$crate" --lib -- \
        --test-threads="$RUST_TEST_THREADS"
  fi
done

# Stage 5: Deterministic Node qualification, version, and CI/release contract tests.
[[ -d scripts/suite && ! -L scripts/suite ]] || die "scripts/suite directory missing or symlink"
for mjs in scripts/version.test.mjs scripts/ci-local.test.mjs scripts/qualify-suite.mjs scripts/raw-qualification.mjs; do
  [[ -f "$mjs" && ! -L "$mjs" ]] || die "Missing or symlinked Node script: $mjs"
done

run_stage "node suite & version tests" \
  "$NODE_BIN" --test scripts/suite/*.test.mjs scripts/version.test.mjs

if (( SKIP_GITLEAKS == 1 )) && ! resolve_gitleaks >/dev/null; then
  warn "Skipping scripts/ci-local.test.mjs (--skip-gitleaks active and gitleaks is not on PATH)"
else
  run_stage "node ci-local & release contract tests" \
    "$NODE_BIN" --test scripts/ci-local.test.mjs
fi

check_qualify_plan() {
  "$NODE_BIN" scripts/qualify-suite.mjs plan --lane candidate | "$NODE_BIN" -e '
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
  "$NODE_BIN" scripts/raw-qualification.mjs self-test

# Stage 6: Post-build fail-closed gitleaks override check + secret scan.
if (( SKIP_GITLEAKS == 0 )); then
  run_stage "gitleaks override check" check_no_gitleaks_overrides
  run_stage "gitleaks secret scan" run_gitleaks_scan
fi

printf '\n[ci-local] ALL STAGES PASSED (%d stages; mem_avail=%sMB swap_free=%sMB)\n' \
  "$stages_run" "$(mem_field_mb MemAvailable)" "$(mem_field_mb SwapFree)"
