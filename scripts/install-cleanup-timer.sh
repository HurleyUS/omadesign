#!/bin/sh
# Install (or with --uninstall remove) the weekly oma-cleanup systemd user timer.
# Review `scripts/oma-cleanup.sh` preview output before enabling it: the timer
# runs with --apply.
set -eu

# Prevent inherited git env vars or CDPATH from redirecting checkout resolution.
unset CDPATH GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES

usage() {
  cat <<'EOF'
Install (or remove) the weekly oma-cleanup systemd user timer.

Usage:
  scripts/install-cleanup-timer.sh [CHECKOUT]
  scripts/install-cleanup-timer.sh [CHECKOUT] --uninstall
  scripts/install-cleanup-timer.sh --uninstall [CHECKOUT]
  scripts/install-cleanup-timer.sh -h | --help

Warning: the installed timer runs `oma-cleanup.sh --apply` weekly and deletes
reclaimable items automatically. Review `scripts/oma-cleanup.sh` preview output
and configure `.oma-cleanup.keep` before enabling it.
EOF
}

reject_control_chars() {
  label="$1"
  value="$2"
  cleaned=$(printf '%sX' "$value" | LC_ALL=C tr -d '[:cntrl:]')
  if [ "$cleaned" != "${value}X" ]; then
    printf 'install-cleanup-timer: %s contains newline or control characters\n' "$label" >&2
    exit 2
  fi
}

require_absolute_path() {
  label="$1"
  value="$2"
  case "$value" in
    /*) ;;
    *)
      printf 'install-cleanup-timer: %s must be an absolute path\n' "$label" >&2
      exit 2
      ;;
  esac
}

uninstall=0
checkout_arg=""
checkout_set=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --uninstall)
      uninstall=1
      ;;
    --)
      shift
      if [ "$#" -gt 1 ] || { [ "$#" -eq 1 ] && [ "$checkout_set" = 1 ]; }; then
        printf 'install-cleanup-timer: unexpected extra argument\n' >&2
        usage >&2
        exit 2
      fi
      if [ "$#" -eq 1 ]; then
        if [ -z "$1" ]; then
          printf 'install-cleanup-timer: CHECKOUT cannot be empty\n' >&2
          usage >&2
          exit 2
        fi
        checkout_arg="$1"
        checkout_set=1
      fi
      break
      ;;
    -*)
      printf 'install-cleanup-timer: unknown option\n' >&2
      usage >&2
      exit 2
      ;;
    *)
      if [ -z "$1" ]; then
        printf 'install-cleanup-timer: CHECKOUT cannot be empty\n' >&2
        usage >&2
        exit 2
      fi
      if [ "$checkout_set" = 1 ]; then
        printf 'install-cleanup-timer: unexpected extra argument\n' >&2
        usage >&2
        exit 2
      fi
      checkout_arg="$1"
      checkout_set=1
      ;;
  esac
  shift
done

xdg_config="${XDG_CONFIG_HOME:-$HOME/.config}"
xdg_data="${XDG_DATA_HOME:-$HOME/.local/share}"
reject_control_chars "XDG_CONFIG_HOME" "$xdg_config"
reject_control_chars "XDG_DATA_HOME" "$xdg_data"
require_absolute_path "XDG_CONFIG_HOME" "$xdg_config"
require_absolute_path "XDG_DATA_HOME" "$xdg_data"

units="$xdg_config/systemd/user"
bin="$xdg_data/omadesign/oma-cleanup.sh"

if [ "$uninstall" = 1 ]; then
  systemctl --user disable --now oma-cleanup.timer 2>/dev/null || true
  rm -f -- "$units/oma-cleanup.service" "$units/oma-cleanup.timer" "$bin"
  systemctl --user daemon-reload
  printf 'Removed oma-cleanup.timer, oma-cleanup.service, and %s\n' "$bin"
  exit 0
fi

here=$(cd -P -- "$(dirname -- "$0")/.." && pwd -P)
if [ "$checkout_set" = 1 ]; then
  reject_control_chars "CHECKOUT" "$checkout_arg"
  target_dir="$checkout_arg"
else
  target_dir="$here"
fi

if [ ! -d "$target_dir" ]; then
  printf 'install-cleanup-timer: CHECKOUT is not an existing directory\n' >&2
  exit 2
fi

if ! common_dir=$(cd -P -- "$target_dir" && git rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
  printf 'install-cleanup-timer: CHECKOUT is not a git repository\n' >&2
  exit 2
fi
case "$common_dir" in
  */.git) ;;
  *)
    printf 'install-cleanup-timer: bare repositories and separated git directories are not supported\n' >&2
    exit 2
    ;;
esac
checkout=${common_dir%/.git}
if [ -z "$checkout" ] || [ "$checkout" = "/" ] || [ ! -d "$checkout" ]; then
  printf 'install-cleanup-timer: resolved CHECKOUT is invalid\n' >&2
  exit 2
fi
checkout=$(cd -P -- "$checkout" && pwd -P)
if [ "$(git -C "$checkout" rev-parse --is-inside-work-tree 2>/dev/null || true)" != "true" ]; then
  printf 'install-cleanup-timer: resolved CHECKOUT is not a git working tree\n' >&2
  exit 2
fi

reject_control_chars "CHECKOUT" "$checkout"
require_absolute_path "CHECKOUT" "$checkout"
# WorkingDirectory= in systemd does not strip quotes; trailing backslash causes
# INI line continuation and trailing spaces/tabs are trimmed by systemd.syntax(7).
case "$checkout" in
  *\\|*[[:blank:]])
    printf 'install-cleanup-timer: CHECKOUT cannot end with a backslash or whitespace\n' >&2
    exit 2
    ;;
esac

wd=$(printf '%s\n' "$checkout" | sed 's/%/%%/g')
exec_bin=$(printf '%s\n' "$bin" | sed 's/\\/\\\\/g; s/"/\\"/g; s/%/%%/g; s/[$]/&&/g')

mkdir -p -- "$units" "$(dirname -- "$bin")"
# The main checkout may be on any branch, so the timer runs an installed copy
# of oma-cleanup.sh instead of the checkout's scripts/ directory.
install -m 755 -- "$here/scripts/oma-cleanup.sh" "$bin"

tmp=""
cleanup_tmp() {
  if [ -n "$tmp" ]; then
    rm -f -- "$tmp"
    tmp=""
  fi
}
trap 'cleanup_tmp' EXIT
trap 'cleanup_tmp; trap - HUP EXIT; kill -s HUP $$' HUP
trap 'cleanup_tmp; trap - INT EXIT; kill -s INT $$' INT
trap 'cleanup_tmp; trap - TERM EXIT; kill -s TERM $$' TERM

tmp=$(mktemp "$units/.oma-cleanup.service.XXXXXX")
saw_wd=0
saw_exec=0
while IFS= read -r line || [ -n "$line" ]; do
  case "$line" in
    WorkingDirectory=*)
      printf 'WorkingDirectory=%s\n' "$wd"
      saw_wd=1
      ;;
    ExecStart=*)
      printf 'ExecStart=/usr/bin/env bash -- "%s" --apply\n' "$exec_bin"
      saw_exec=1
      ;;
    *)
      printf '%s\n' "$line"
      ;;
  esac
done < "$here/scripts/systemd/oma-cleanup.service" > "$tmp"

if [ "$saw_wd" != 1 ] || [ "$saw_exec" != 1 ]; then
  printf 'install-cleanup-timer: service template missing WorkingDirectory= or ExecStart=\n' >&2
  exit 1
fi

chmod 644 -- "$tmp"
mv -f -- "$tmp" "$units/oma-cleanup.service"
tmp=""
install -m 644 -- "$here/scripts/systemd/oma-cleanup.timer" "$units/oma-cleanup.timer"

systemctl --user daemon-reload
systemctl --user enable --now oma-cleanup.timer
systemctl --user list-timers oma-cleanup.timer --no-pager
