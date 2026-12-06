#!/usr/bin/env bash
# Preview (default) or apply cleanup of merged worktrees/branches and stale
# build output in an omadesign checkout. See docs/cleanup.md.
set -euo pipefail

# Prevent inherited hook/wrapper git env vars or CDPATH from redirecting paths.
unset CDPATH GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES
# Never trigger promisor lazy fetches in partial/blobless clones.
export GIT_NO_LAZY_FETCH=1

usage() {
  cat <<'EOF'
Preview (default) or apply cleanup of merged worktrees/branches and stale
build output in an omadesign checkout. See docs/cleanup.md.

Usage:
  scripts/oma-cleanup.sh [OPTIONS]

Options:
  --apply            Delete what the preview lists (default is preview only)
  --keep GLOB        Protect matching paths or branches (repeatable)
  --keep=GLOB        Same as --keep GLOB
  -h, --help         Show this help and exit

Environment variables (non-negative integers 0..999999999, no leading zeros):
  OMA_CLEANUP_ARTIFACT_DAYS   .artifacts/ age threshold in days (default: 14)
  OMA_CLEANUP_TARGET_DAYS     linked worktree target/ idle days (default: 14)
  OMA_CLEANUP_DIST_KEEP       newest dist/ versions to keep (default: 3)

Never touches:
  - master, main, wip/*, the main checkout, and the invoking worktree
    (including their checked-out branches and target/ directories)
  - locked worktrees, active git operations (rebase/bisect/merge/etc.),
    worktrees with uncommitted/untracked/non-rebuildable ignored files,
    worktrees with an active Cargo lock, worktrees containing a nested
    worktree, or worktrees holding protected .artifacts/ or dist/
  - remote branches
  - anything matched by --keep or .oma-cleanup.keep at the main repo root
  - anything under .artifacts/craft-gap-stack/implementation
EOF
}

sanitize_for_error() {
  local raw=$1
  if [[ $raw == *[[:cntrl:]]* ]]; then
    printf '%s' "(contains control characters)"
  else
    printf '%s' "$raw"
  fi
}

require_nonneg_int() {
  local name=$1 val=$2
  local LC_ALL=C re='^(0|[1-9][0-9]{0,8})$'
  if [[ ! $val =~ $re ]]; then
    printf 'oma-cleanup: invalid %s=%s (expected a non-negative integer 0..999999999 without leading zeros)\n' \
      "$name" "$(sanitize_for_error "$val")" >&2
    exit 2
  fi
}

apply=0
cli_keep_used=0
# Always kept (Michael, 2026-10-27): the craft-gap-stack implementation
# evidence tree, including its RAW camera data, whatever its age.
keep=(".artifacts/craft-gap-stack/implementation")

while [ "$#" -gt 0 ]; do
  case "$1" in
    --apply)
      apply=1
      ;;
    --keep)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        printf 'oma-cleanup: --keep requires a non-empty GLOB argument\n' >&2
        usage >&2
        exit 2
      fi
      keep+=("$2")
      cli_keep_used=1
      shift
      ;;
    --keep=*)
      keep_val=${1#--keep=}
      if [ -z "$keep_val" ]; then
        printf 'oma-cleanup: --keep requires a non-empty GLOB argument\n' >&2
        usage >&2
        exit 2
      fi
      keep+=("$keep_val")
      cli_keep_used=1
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'oma-cleanup: unknown option: %s\n' "$(sanitize_for_error "$1")" >&2
      usage >&2
      exit 2
      ;;
  esac
  shift
done

artifact_days=${OMA_CLEANUP_ARTIFACT_DAYS-14}
target_days=${OMA_CLEANUP_TARGET_DAYS-14}
dist_keep=${OMA_CLEANUP_DIST_KEEP-3}
require_nonneg_int "OMA_CLEANUP_ARTIFACT_DAYS" "$artifact_days"
require_nonneg_int "OMA_CLEANUP_TARGET_DAYS" "$target_days"
require_nonneg_int "OMA_CLEANUP_DIST_KEEP" "$dist_keep"

probe_objdir=""
cleanup_tmp() {
  if [ -n "$probe_objdir" ] && [ -d "$probe_objdir" ]; then
    rm -rf -- "$probe_objdir" 2>/dev/null || true
    probe_objdir=""
  fi
}
trap 'cleanup_tmp' EXIT
trap 'cleanup_tmp; trap - HUP EXIT; kill -s HUP $$' HUP
trap 'cleanup_tmp; trap - INT EXIT; kill -s INT $$' INT
trap 'cleanup_tmp; trap - TERM EXIT; kill -s TERM $$' TERM

current_branch() { # $1 = worktree path; outputs local branch name or empty
  local ref=""
  ref=$(git --no-optional-locks -C "$1" symbolic-ref -q HEAD 2>/dev/null || true)
  case "$ref" in
    refs/heads/*) printf '%s' "${ref#refs/heads/}" ;;
  esac
}

if ! invoking_root=$(git --no-optional-locks rev-parse --path-format=absolute --show-toplevel 2>/dev/null); then
  printf 'oma-cleanup: must be run inside a git working tree\n' >&2
  exit 1
fi
invoking_root=$(cd -P -- "$invoking_root" && pwd -P)
invoking_branch=$(current_branch "$invoking_root")

if ! common_dir=$(git --no-optional-locks rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
  printf 'oma-cleanup: could not resolve git common directory\n' >&2
  exit 1
fi
if [[ $common_dir != */.git ]]; then
  printf 'oma-cleanup: bare repositories and separated git directories are not supported\n' >&2
  exit 1
fi
root=${common_dir%/.git}
if [ -z "$root" ] || [ "$root" = "/" ] || [ ! -d "$root" ]; then
  printf 'oma-cleanup: resolved repository root is invalid\n' >&2
  exit 1
fi
root=$(cd -P -- "$root" && pwd -P)
common_dir=$(cd -P -- "$common_dir" && pwd -P)
if [ "$(git --no-optional-locks -C "$root" rev-parse --is-inside-work-tree 2>/dev/null || true)" != "true" ]; then
  printf 'oma-cleanup: resolved root is not a git working tree: %s\n' "$root" >&2
  exit 1
fi
cd -P -- "$root"

if [ "$invoking_root" = "$root" ]; then
  main_branch=$invoking_branch
else
  main_branch=$(current_branch "$root")
fi

if [ -e .oma-cleanup.keep ] || [ -L .oma-cleanup.keep ]; then
  if [ ! -f .oma-cleanup.keep ] || [ ! -r .oma-cleanup.keep ]; then
    printf 'oma-cleanup: .oma-cleanup.keep exists but is not a readable regular file\n' >&2
    exit 1
  fi
  while IFS= read -r line || [ -n "$line" ]; do
    line=${line%$'\r'}
    line=${line#"${line%%[!$' \t']*}"}
    line=${line%"${line##*[!$' \t']}"}
    case "$line" in
      ''|'#'*) ;;
      *) keep+=("$line") ;;
    esac
  done < .oma-cleanup.keep
fi

# Pre-normalize keep rules once for hot path/branch checks.
keep_norm=()
for pattern in "${keep[@]+"${keep[@]}"}"; do
  p=$pattern
  while [[ $p == ./* ]]; do p=${p#./}; done
  while [[ $p == */ && $p != "/" ]]; do p=${p%/}; done
  [ -n "$p" ] || continue
  keep_norm+=("$p")
done

base=""
base_ref=""
if base=$(git --no-optional-locks rev-parse --verify -q 'refs/remotes/origin/master^{commit}' 2>/dev/null); then
  base_ref="origin/master"
elif base=$(git --no-optional-locks rev-parse --verify -q 'refs/heads/master^{commit}' 2>/dev/null); then
  base_ref="master"
else
  printf 'oma-cleanup: cannot resolve base branch (neither origin/master nor master exists)\n' >&2
  exit 1
fi

if [ "$apply" = 1 ] && command -v flock >/dev/null 2>&1; then
  lock_file="$common_dir/oma-cleanup.lock"
  if [ -L "$lock_file" ] || { [ -e "$lock_file" ] && [ ! -f "$lock_file" ]; }; then
    printf 'oma-cleanup: lock file is not a regular file: %s\n' "$lock_file" >&2
    exit 1
  fi
  if ! exec 8>>"$lock_file"; then
    printf 'oma-cleanup: could not open lock file: %s\n' "$lock_file" >&2
    exit 1
  fi
  if ! flock -n 8; then
    printf 'oma-cleanup: another oma-cleanup --apply run is already active; skipping\n' >&2
    exit 0
  fi
fi

# shellcheck disable=SC2053
kept_branch() { # $1 = branch name
  local item=$1 p
  for p in "${keep_norm[@]+"${keep_norm[@]}"}"; do
    if [[ $item == "$p" || $item == $p || $item == "$p"/* || $item == $p/* || $item == *"/$p" || $item == */$p ]]; then
      return 0
    fi
  done
  return 1
}

# shellcheck disable=SC2053
kept_path() { # $1 = absolute or repo-relative path
  local item=$1 abs="" rel="" p
  if [[ $item == /* ]]; then
    abs=$item
    if [[ $abs == "$root" ]]; then
      rel=""
    elif [[ $abs == "$root"/* ]]; then
      rel=${abs#"$root"/}
    fi
  else
    rel=${item#./}
    while [[ $rel == ./* ]]; do rel=${rel#./}; done
    abs="$root/$rel"
  fi
  while [[ $abs == */ && $abs != "/" ]]; do abs=${abs%/}; done
  while [[ $rel == */ && $rel != "/" ]]; do rel=${rel%/}; done

  for p in "${keep_norm[@]+"${keep_norm[@]}"}"; do
    if [[ $p == /* ]]; then
      if [[ $abs == "$p" || $abs == "$p"/* || $abs == $p || $abs == $p/* ]]; then
        return 0
      fi
    else
      if [ -n "$rel" ] && [[ $rel == "$p" || $rel == "$p"/* || $rel == $p || $rel == $p/* || $rel == *"/$p" || $rel == *"/$p"/* || $rel == */$p || $rel == */$p/* ]]; then
        return 0
      fi
      if [[ $abs == "$p" || $abs == "$p"/* || $abs == $p || $abs == $p/* || $abs == *"/$p" || $abs == *"/$p"/* || $abs == */$p || $abs == */$p/* ]]; then
        return 0
      fi
    fi
  done
  return 1
}

protected_branch() {
  local br=$1
  [ -n "$br" ] || return 1
  case "$br" in master|main|wip/*) return 0 ;; esac
  [ -n "$main_branch" ] && [ "$br" = "$main_branch" ] && return 0
  [ -n "$invoking_branch" ] && [ "$br" = "$invoking_branch" ] && return 0
  kept_branch "$br"
}

has_active_cargo_lock() { # $1 = target dir path; returns 0 if locked or check fails closed
  local lock_path="$1/.cargo-lock"
  if [ -L "$lock_path" ]; then
    return 0
  fi
  [ -f "$lock_path" ] || return 1
  if ! command -v flock >/dev/null 2>&1; then
    return 0
  fi
  if ! (exec 9< "$lock_path" && flock -n -x 9); then
    return 0
  fi
  return 1
}

ensure_probe_objdir() {
  if [ -n "$probe_objdir" ]; then
    return 0
  fi
  local dir alt_path escaped
  dir=$(mktemp -d) || return 1
  mkdir -p -- "$dir/info" || { rm -rf -- "$dir"; return 1; }
  alt_path="$common_dir/objects"
  if [[ $alt_path == *'"'* || $alt_path == *'\'* || $alt_path == '#'* || $alt_path == *$'\n'* ]]; then
    escaped=${alt_path//\\/\\\\}
    escaped=${escaped//\"/\\\"}
    escaped=${escaped//$'\n'/\\n}
    printf '"%s"\n' "$escaped" > "$dir/info/alternates" || { rm -rf -- "$dir"; return 1; }
  else
    printf '%s\n' "$alt_path" > "$dir/info/alternates" || { rm -rf -- "$dir"; return 1; }
  fi
  probe_objdir=$dir
  return 0
}

declare -A merged_cache=()

is_merged_oid() { # $1 = full commit OID
  local tip_oid=$1 mb cherry_out padded merges_out tip_meta tip_parents tip_tree mb_tree squash squash_out
  mb=$(git --no-optional-locks merge-base "$base" "$tip_oid" 2>/dev/null) || return 1
  if [ "$mb" = "$tip_oid" ]; then
    return 0
  fi
  if [ "$mb" = "$base" ]; then
    return 1
  fi
  cherry_out=$(git --no-optional-locks cherry "$base" "$tip_oid" 2>/dev/null) || return 1
  padded=$'\n'"$cherry_out"
  if [ -n "$cherry_out" ] && [[ $padded != *$'\n+'* ]] && [[ $padded == *$'\n-'* ]]; then
    merges_out=$(git --no-optional-locks rev-list --merges -n 1 "$base..$tip_oid" 2>/dev/null) || return 1
    if [ -z "$merges_out" ]; then
      return 0
    fi
  fi
  tip_meta=$(git --no-optional-locks show -s --format='%P%x09%T' "$tip_oid" 2>/dev/null) || return 1
  tip_parents=${tip_meta%%$'\t'*}
  tip_tree=${tip_meta#*$'\t'}
  if [ "$tip_parents" = "$mb" ]; then
    return 1
  fi
  mb_tree=$(git --no-optional-locks rev-parse --verify -q "${mb}^{tree}" 2>/dev/null) || return 1
  if [ "$tip_tree" = "$mb_tree" ]; then
    return 1
  fi
  ensure_probe_objdir || return 1
  squash=$(GIT_OBJECT_DIRECTORY="$probe_objdir" \
    GIT_AUTHOR_NAME=oma-cleanup GIT_AUTHOR_EMAIL=oma-cleanup@invalid GIT_AUTHOR_DATE='@0 +0000' \
    GIT_COMMITTER_NAME=oma-cleanup GIT_COMMITTER_EMAIL=oma-cleanup@invalid GIT_COMMITTER_DATE='@0 +0000' \
    git --no-optional-locks -c commit.gpgsign=false commit-tree --no-gpg-sign "$tip_tree" -p "$mb" -m squash-probe 2>/dev/null) || return 1
  squash_out=$(GIT_OBJECT_DIRECTORY="$probe_objdir" \
    git --no-optional-locks cherry "$base" "$squash" 2>/dev/null) || return 1
  [[ $'\n'"$squash_out" == *$'\n-'* ]]
}

merged() { # $1 = commit-ish or OID; true when merged, rebased or squash-merged into base
  local tip=$1 tip_oid cached
  local LC_ALL=C hex_re='^[0-9a-f]{40}([0-9a-f]{24})?$'
  if [[ $tip =~ $hex_re ]]; then
    tip_oid=$tip
    cached=${merged_cache["$tip_oid"]:-}
    if [ "$cached" = "1" ]; then
      return 0
    elif [ "$cached" = "0" ]; then
      return 1
    fi
  fi
  tip_oid=$(git --no-optional-locks rev-parse --verify -q "${tip}^{commit}" 2>/dev/null) || return 1
  [ -n "$tip_oid" ] || return 1
  cached=${merged_cache["$tip_oid"]:-}
  if [ "$cached" = "1" ]; then
    return 0
  elif [ "$cached" = "0" ]; then
    return 1
  fi
  if is_merged_oid "$tip_oid"; then
    merged_cache["$tip_oid"]="1"
    return 0
  else
    merged_cache["$tip_oid"]="0"
    return 1
  fi
}

pending=0
had_error=0
say() {
  pending=$((pending + 1))
  if [ "$apply" = 1 ]; then
    printf 'delete: %s\n' "$*"
  else
    printf 'would delete: %s\n' "$*"
  fi
}

size_out=""
measure_size() {
  local raw=""
  raw=$(du -shx -- "$1" 2>/dev/null) || true
  if [ -n "$raw" ]; then
    size_out=${raw%%$'\t'*}
  else
    size_out="?"
  fi
}

declare -A worktree_branch=()
declare -A worktree_head=()
declare -A worktree_locked=()
declare -A worktree_prunable=()
declare -A worktree_in_op=()
declare -A worktree_bad_meta=()
declare -A worktree_valid=()
declare -A in_op_branch=()
worktrees=()

mapfile -d '' -t wt_records < <(git --no-optional-locks worktree list --porcelain -z)
wait "$!"

path=""
for rec in "${wt_records[@]}"; do
  case "$rec" in
    "worktree "*)
      path=${rec#worktree }
      if [ -d "$path" ]; then
        if resolved=$(cd -P -- "$path" 2>/dev/null && pwd -P); then
          path=$resolved
        fi
      fi
      worktrees+=("$path")
      worktree_branch["$path"]=""
      worktree_head["$path"]=""
      ;;
    "HEAD "*)
      if [ -n "$path" ]; then
        worktree_head["$path"]=${rec#HEAD }
      fi
      ;;
    "branch refs/heads/"*)
      if [ -n "$path" ]; then
        worktree_branch["$path"]=${rec#branch refs/heads/}
      fi
      ;;
    locked|"locked "*)
      if [ -n "$path" ]; then
        worktree_locked["$path"]=1
      fi
      ;;
    prunable|"prunable "*)
      if [ -n "$path" ]; then
        worktree_prunable["$path"]=1
      fi
      ;;
    "")
      path=""
      ;;
  esac
done

if [ "${#worktrees[@]}" -eq 0 ]; then
  printf 'oma-cleanup: git worktree list returned no worktrees\n' >&2
  exit 1
fi

# Inspect every worktree (including main and invoking) for valid ownership and
# active git operations so reused directories, paused rebase/bisect worktrees,
# and their detached branches stay protected across all passes.
for w in "${worktrees[@]}"; do
  [ -d "$w" ] || continue
  if [ "$w" = "$root" ]; then
    [ -e "$w/.git" ] || { worktree_bad_meta["$w"]=1; continue; }
  else
    # A linked worktree must have a regular .git file pointing back to $common_dir.
    if [ ! -f "$w/.git" ] || [ -L "$w/.git" ]; then
      worktree_bad_meta["$w"]=1
      continue
    fi
  fi
  if ! wt_gitdir=$(git --no-optional-locks -C "$w" rev-parse --path-format=absolute --git-dir 2>/dev/null); then
    worktree_bad_meta["$w"]=1
    continue
  fi
  if ! wt_common=$(git --no-optional-locks -C "$w" rev-parse --path-format=absolute --git-common-dir 2>/dev/null); then
    worktree_bad_meta["$w"]=1
    continue
  fi
  if ! wt_common=$(cd -P -- "$wt_common" 2>/dev/null && pwd -P) || [ "$wt_common" != "$common_dir" ]; then
    worktree_bad_meta["$w"]=1
    continue
  fi
  if ! wt_top=$(git --no-optional-locks -C "$w" rev-parse --path-format=absolute --show-toplevel 2>/dev/null); then
    worktree_bad_meta["$w"]=1
    continue
  fi
  if ! wt_top=$(cd -P -- "$wt_top" 2>/dev/null && pwd -P) || [ "$wt_top" != "$w" ]; then
    worktree_bad_meta["$w"]=1
    continue
  fi
  worktree_valid["$w"]=1
  for marker in rebase-merge rebase-apply MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD BISECT_LOG sequencer; do
    if [ -e "$wt_gitdir/$marker" ]; then
      worktree_in_op["$w"]=1
      break
    fi
  done
  for op_file in "$wt_gitdir/rebase-merge/head-name" "$wt_gitdir/rebase-apply/head-name" "$wt_gitdir/BISECT_START"; do
    if [ -f "$op_file" ] && [ -r "$op_file" ]; then
      IFS= read -r op_br < "$op_file" || true
      op_br=${op_br%$'\r'}
      op_br=${op_br#refs/heads/}
      if [ -n "$op_br" ]; then
        in_op_branch["$op_br"]=1
      fi
    fi
  done
done

has_linked_worktree_under_artifacts=0
for w in "${worktrees[@]}"; do
  if [ "$w" = "$root" ]; then
    continue
  fi
  if [[ $w == "$root/.artifacts" || $w == "$root/.artifacts"/* ]]; then
    has_linked_worktree_under_artifacts=1
    break
  fi
done

dir_is_in_worktree() { # true when $1 itself is (or is inside) a registered linked worktree
  local p=$1 w
  for w in "${worktrees[@]}"; do
    if [ "$w" = "$root" ]; then
      continue
    fi
    if [[ $p == "$w" || $p == "$w"/* ]]; then
      return 0
    fi
  done
  return 1
}

inside_worktree() { # true when $1 is inside (or ancestor of) a registered linked worktree
  local p=$1 w
  for w in "${worktrees[@]}"; do
    if [ "$w" = "$root" ]; then
      continue
    fi
    if [[ $p == "$w" || $p == "$w"/* || $w == "$p"/* ]]; then
      return 0
    fi
  done
  return 1
}

contains_nested_worktree() { # true when any other registered worktree/root lives inside $1
  local parent=$1 other
  for other in "${worktrees[@]}" "$root" "$invoking_root"; do
    if [ "$other" != "$parent" ] && [[ $other == "$parent"/* ]]; then
      return 0
    fi
  done
  return 1
}

dir_contains_or_is_worktree() { # true when any registered worktree/root equals or lives inside $1
  local dir=$1 other
  for other in "${worktrees[@]}" "$root" "$invoking_root"; do
    if [[ $other == "$dir" || $other == "$dir"/* ]]; then
      return 0
    fi
  done
  return 1
}

worktree_has_protected_dir() { # $1 = worktree path, $2 = subdir name (.artifacts or dist)
  local wt=$1 sub=$2 dir="$1/$2" entry rel
  if [ -L "$dir" ]; then
    return 0
  fi
  [ -e "$dir" ] || return 1
  if kept_path "$sub" || kept_path "$dir"; then
    return 0
  fi
  [ -d "$dir" ] || return 1
  if [ "$sub" = ".artifacts" ] && [ -e "$dir/craft-gap-stack/implementation" ]; then
    return 0
  fi
  # Fast C-side check when only the default craft-gap-stack keep rule is active.
  if [ "${#keep_norm[@]}" -eq 1 ] && [ "${keep_norm[0]}" = ".artifacts/craft-gap-stack/implementation" ]; then
    local hit=""
    if ! hit=$(find -P "$dir" -mindepth 1 -path '*/.artifacts/craft-gap-stack/implementation' -print -quit 2>/dev/null); then
      return 0
    fi
    if [ -n "$hit" ]; then
      return 0
    fi
    return 1
  fi
  local fd pid found=0
  exec {fd}< <(exec find -P "$dir" -mindepth 1 -print0 2>/dev/null)
  pid=$!
  while IFS= read -r -d '' entry; do
    rel=${entry#"$wt"/}
    if kept_path "$rel" || kept_path "$entry"; then
      found=1
      break
    fi
  done <&"$fd"
  exec {fd}<&-
  if [ "$found" = 1 ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    return 0
  fi
  if ! wait "$pid"; then
    return 0
  fi
  return 1
}

# Pre-scan stale worktree registrations against git's 1h expiry grace window
# under LC_ALL=C so preview output matches what --apply will prune on any locale.
declare -A stale_eligible=()
prune_dry=""
if prune_dry=$(LC_ALL=C git --no-optional-locks worktree prune --dry-run --verbose --expire=1.hour.ago 2>&1); then
  while IFS= read -r pline; do
    case "$pline" in
      "Removing worktrees/"*:*)
        wt_id=${pline#Removing worktrees/}
        wt_id=${wt_id%: *}
        admin_dir="$common_dir/worktrees/$wt_id"
        if [ -f "$admin_dir/gitdir" ] && [ -r "$admin_dir/gitdir" ]; then
          IFS= read -r gd_target < "$admin_dir/gitdir" || true
          gd_target=${gd_target%$'\r'}
          if [[ $gd_target != /* ]]; then
            if command -v realpath >/dev/null 2>&1; then
              if resolved_gd=$(cd -P -- "$admin_dir" 2>/dev/null && realpath -m -- "$gd_target" 2>/dev/null); then
                gd_target=$resolved_gd
              fi
            fi
          fi
          gd_target=${gd_target%/.git}
          if [ -d "$gd_target" ]; then
            if resolved_gd=$(cd -P -- "$gd_target" 2>/dev/null && pwd -P); then
              gd_target=$resolved_gd
            fi
          fi
          if [ -n "$gd_target" ]; then
            stale_eligible["$gd_target"]=1
          fi
        fi
        ;;
    esac
  done <<< "$prune_dry"
fi

protected_missing=0
for w in "${worktrees[@]}"; do
  if [ "$w" = "$root" ] || [ "$w" = "$invoking_root" ]; then
    continue
  fi
  if [ ! -d "$w" ] || [ -n "${worktree_prunable["$w"]:-}" ]; then
    if [ -z "${worktree_locked["$w"]:-}" ]; then
      br=${worktree_branch["$w"]:-}
      if kept_path "$w" || { [ -n "$br" ] && protected_branch "$br"; }; then
        protected_missing=1
      fi
    fi
  fi
done

printf '== worktrees merged into %s (%s)\n' "$base_ref" "${base:0:8}"
declare -A removed_worktree=()
has_eligible_stale=0
for w in "${worktrees[@]}"; do
  if [ "$w" = "$root" ] || [ "$w" = "$invoking_root" ]; then
    continue
  fi
  branch=${worktree_branch["$w"]:-}
  if [ -n "${worktree_locked["$w"]:-}" ]; then
    printf 'keep (locked): %s\n' "$w"
    continue
  fi
  if kept_path "$w"; then
    printf 'keep (matched keep rule): %s\n' "$w"
    continue
  fi
  if [ -n "$branch" ] && protected_branch "$branch"; then
    printf 'keep (protected branch %s): %s\n' "$branch" "$w"
    continue
  fi
  if [ ! -d "$w" ] || [ -n "${worktree_prunable["$w"]:-}" ]; then
    if [ "$protected_missing" = 1 ]; then
      printf 'keep (stale registration; prune skipped because a protected worktree is missing): %s\n' "$w"
    elif [ -n "${stale_eligible["$w"]:-}" ]; then
      say "stale worktree registration $w"
      has_eligible_stale=1
    else
      printf 'keep (stale registration within 1h grace window): %s\n' "$w"
    fi
    continue
  fi
  if [ -z "${worktree_valid["$w"]:-}" ] || [ -n "${worktree_bad_meta["$w"]:-}" ]; then
    printf 'keep (invalid worktree metadata): %s\n' "$w"
    continue
  fi
  if [ -n "${worktree_in_op["$w"]:-}" ]; then
    printf 'keep (git operation in progress): %s\n' "$w"
    continue
  fi
  if contains_nested_worktree "$w"; then
    printf 'keep (contains nested worktree): %s\n' "$w"
    continue
  fi
  if [ -d "$w/target" ] && [ ! -L "$w/target" ] && has_active_cargo_lock "$w/target"; then
    printf 'keep (active cargo lock): %s\n' "$w"
    continue
  fi

  # Single fail-closed git status -z pass: checks dirty/untracked/submodules and ignored local files.
  dirty=0
  extras=()
  extra_count=0
  expect_orig=0
  exec {status_fd}< <(git --no-optional-locks -c core.quotePath=false -C "$w" status --porcelain=v1 -z --untracked-files=normal --ignored=matching 2>/dev/null)
  status_pid=$!
  while IFS= read -r -d '' rec; do
    if [ "$expect_orig" = 1 ]; then
      expect_orig=0
      continue
    fi
    xy=${rec:0:2}
    rel=${rec:3}
    if [ "$xy" = "!!" ]; then
      case "$rel" in
        target|target/*|dist|dist/*|node_modules|node_modules/*|site/node_modules|site/node_modules/*|remotion/node_modules|remotion/node_modules/*|.artifacts|.artifacts/*|.test-scratch|.test-scratch/*)
          ;;
        *)
          if [ "$extra_count" -lt 3 ]; then
            extras+=("$rel")
          fi
          extra_count=$((extra_count + 1))
          ;;
      esac
    else
      dirty=1
      case "$xy" in
        *R*|*C*) expect_orig=1 ;;
      esac
    fi
  done <&"$status_fd"
  exec {status_fd}<&-
  if ! wait "$status_pid"; then
    printf 'keep (git status failed): %s\n' "$w"
    continue
  fi
  if [ "$dirty" = 1 ]; then
    printf 'keep (uncommitted changes): %s\n' "$w"
    continue
  fi
  if [ "$extra_count" -gt 0 ]; then
    extra_list=${extras[0]}
    for ((ei = 1; ei < ${#extras[@]}; ei++)); do
      extra_list+=", ${extras[$ei]}"
    done
    printf 'keep (ignored local files: %s): %s\n' "$extra_list" "$w"
    continue
  fi

  head_ref=${worktree_head["$w"]:-}
  if ! live_head=$(git --no-optional-locks -C "$w" rev-parse --verify -q 'HEAD^{commit}' 2>/dev/null); then
    printf 'keep (unborn or unreadable HEAD): %s\n' "$w"
    continue
  fi
  live_br=$(current_branch "$w")
  if [ -n "$head_ref" ] && { [ "$live_head" != "$head_ref" ] || [ "$live_br" != "$branch" ]; }; then
    printf 'keep (HEAD moved during cleanup): %s\n' "$w"
    continue
  fi
  if merged "$live_head"; then
    if worktree_has_protected_dir "$w" ".artifacts"; then
      printf 'keep (protected .artifacts): %s\n' "$w"
      continue
    fi
    if worktree_has_protected_dir "$w" "dist"; then
      printf 'keep (protected dist): %s\n' "$w"
      continue
    fi
    measure_size "$w"
    say "worktree $w [${branch:-detached}] ($size_out)"
    if [ "$apply" = 1 ]; then
      cur_head=$(git --no-optional-locks -C "$w" rev-parse --verify -q 'HEAD^{commit}' 2>/dev/null || true)
      cur_br=$(current_branch "$w")
      if [ "$cur_head" != "$live_head" ] || [ "$cur_br" != "$branch" ]; then
        printf 'oma-cleanup: warning: worktree %s moved during cleanup; skipping remove\n' "$w" >&2
        had_error=1
      elif git worktree remove -- "$w"; then
        removed_worktree["$w"]=1
      else
        printf 'oma-cleanup: warning: failed to remove worktree %s\n' "$w" >&2
        had_error=1
      fi
    else
      removed_worktree["$w"]=1
    fi
  fi
done

if [ "$has_eligible_stale" = 1 ] && [ "$protected_missing" = 0 ] && [ "$apply" = 1 ]; then
  if ! git worktree prune --expire=1.hour.ago; then
    printf 'oma-cleanup: warning: git worktree prune failed\n' >&2
    had_error=1
  fi
fi

# Single source of truth for branches still checked out or mid-operation.
declare -A active_branch=()
for w in "${worktrees[@]}"; do
  if [ -n "${removed_worktree["$w"]:-}" ]; then
    continue
  fi
  br=${worktree_branch["$w"]:-}
  if [ -n "$br" ]; then
    active_branch["$br"]=1
  fi
done
for br in "${!in_op_branch[@]}"; do
  if [ -n "$br" ]; then
    active_branch["$br"]=1
  fi
done

printf '== local branches merged into %s (%s)\n' "$base_ref" "${base:0:8}"
mapfile -t branch_lines < <(git --no-optional-locks for-each-ref --format='%(refname:lstrip=2)%09%(objectname)%09%(objectname:short)' refs/heads)
wait "$!"
for bline in "${branch_lines[@]}"; do
  [ -n "$bline" ] || continue
  IFS=$'\t' read -r branch oid short_oid <<< "$bline"
  [ -n "$branch" ] || continue
  protected_branch "$branch" && continue
  if [ -n "${active_branch["$branch"]:-}" ]; then
    continue
  fi
  if merged "$oid"; then
    say "branch $branch ($short_oid)"
    if [ "$apply" = 1 ]; then
      cur_oid=$(git --no-optional-locks rev-parse --verify -q "refs/heads/$branch" 2>/dev/null || true)
      if [ "$cur_oid" != "$oid" ]; then
        printf 'oma-cleanup: warning: branch %s moved during cleanup; skipping delete\n' "$branch" >&2
        had_error=1
      elif ! git branch -D -- "$branch"; then
        printf 'oma-cleanup: warning: failed to delete branch %s\n' "$branch" >&2
        had_error=1
      fi
    fi
  fi
done

printf '== target/ dirs untouched for %s+ days\n' "$target_days"
for w in "${worktrees[@]}"; do
  if [ "$w" = "$root" ] || [ "$w" = "$invoking_root" ]; then
    continue
  fi
  if [ -n "${removed_worktree["$w"]:-}" ]; then
    continue
  fi
  if [ -n "${worktree_prunable["$w"]:-}" ] || [ -z "${worktree_valid["$w"]:-}" ] || [ -n "${worktree_bad_meta["$w"]:-}" ]; then
    continue
  fi
  if [ -n "${worktree_locked["$w"]:-}" ]; then
    continue
  fi
  if [ -n "${worktree_in_op["$w"]:-}" ]; then
    continue
  fi
  branch=${worktree_branch["$w"]:-}
  if [ -n "$branch" ] && protected_branch "$branch"; then
    continue
  fi
  t="$w/target"
  if [ ! -d "$t" ] || [ -L "$t" ]; then
    continue
  fi
  if dir_contains_or_is_worktree "$t"; then
    continue
  fi
  if kept_path "$w" || kept_path "$t"; then
    continue
  fi
  if has_active_cargo_lock "$t"; then
    printf 'keep (active cargo lock): %s\n' "$t"
    continue
  fi
  if ! recent_target=$(find -P "$t" -maxdepth 4 -newermt "-${target_days} days" -print -quit 2>/dev/null); then
    printf 'keep (find failed): %s\n' "$t"
    continue
  fi
  if [ -z "$recent_target" ]; then
    measure_size "$t"
    say "$t ($size_out)"
    if [ "$apply" = 1 ]; then
      if ! rm -rf -- "$t"; then
        printf 'oma-cleanup: warning: failed to remove %s\n' "$t" >&2
        had_error=1
      fi
    fi
  fi
done

dist_ver=""
dist_version() { # $1 = basename under dist/; sets dist_ver (requires MAJOR.MINOR)
  local name=$1
  local re_pre='^omadesign-(installer-)?v?([0-9]+\.[0-9][0-9A-Za-z.+]*-(nightly|rc|beta|alpha)[0-9A-Za-z.+]*)-.+$'
  local re_pre_guard='^omadesign-(installer-)?v?[0-9]+\.[0-9][0-9A-Za-z.+]*-(nightly|rc|beta|alpha)'
  local re_rel='^omadesign-(installer-)?v?([0-9]+\.[0-9][0-9A-Za-z.+]*)-.+$'
  dist_ver=""
  if [[ $name =~ $re_pre ]]; then
    dist_ver=${BASH_REMATCH[2]}
    return 0
  fi
  if [[ $name =~ $re_pre_guard ]]; then
    return 1
  fi
  if [[ $name =~ $re_rel ]]; then
    dist_ver=${BASH_REMATCH[2]}
    return 0
  fi
  return 1
}

printf '== dist/ builds beyond the newest %s versions\n' "$dist_keep"
if [ -d dist ] && [ ! -L dist ]; then
  mapfile -d '' -t dist_raw < <(find -P dist -mindepth 1 -maxdepth 1 -name 'omadesign-*' -print0)
  wait "$!"
  if [ "${#dist_raw[@]}" -gt 0 ]; then
    mapfile -d '' -t dist_raw < <(printf '%s\0' "${dist_raw[@]}" | LC_ALL=C sort -z)
    wait "$!"
    dist_entries=()
    dist_entry_vers=()
    declare -A seen_versions=()
    for f in "${dist_raw[@]}"; do
      base_name=${f#dist/}
      if dist_version "$base_name"; then
        dist_entries+=("$f")
        dist_entry_vers+=("$dist_ver")
        seen_versions["$dist_ver"]=1
      fi
    done
    if [ "${#seen_versions[@]}" -gt 0 ]; then
      # Order alpha < beta < rc < final < nightly (matching scripts/version.mjs
      # where dated nightlies are stamped after the same-base stable release).
      mapfile -t versions < <(
        for v in "${!seen_versions[@]}"; do
          key=$v
          if [[ $key =~ ^([0-9]+\.[0-9][0-9A-Za-z.+]*)-(alpha|beta|rc)(.*)$ ]]; then
            key="${BASH_REMATCH[1]}~${BASH_REMATCH[2]}${BASH_REMATCH[3]}"
          fi
          printf '%s\t%s\n' "$key" "$v"
        done | LC_ALL=C sort -t$'\t' -k1,1V -k2,2 | cut -f2
      )
      wait "$!"
      declare -A prune_version=()
      count=${#versions[@]}
      for ((i = 0; i < count - dist_keep; i++)); do
        prune_version["${versions[$i]}"]=1
      done
      for ((i = 0; i < ${#dist_entries[@]}; i++)); do
        f=${dist_entries[$i]}
        v=${dist_entry_vers[$i]}
        if [ -z "${prune_version["$v"]:-}" ]; then
          continue
        fi
        if inside_worktree "$root/$f" || kept_path "$f"; then
          continue
        fi
        measure_size "$f"
        say "$f ($size_out)"
        if [ "$apply" = 1 ]; then
          if ! rm -rf -- "$f"; then
            printf 'oma-cleanup: warning: failed to remove %s\n' "$f" >&2
            had_error=1
          fi
        fi
      done
    fi
  fi
fi

escape_find_path() {
  local s=$1
  s=${s//\\/\\\\}
  s=${s//\*/\\*}
  s=${s//\?/\\?}
  s=${s//\[/\\[}
  s=${s//\]/\\]}
  printf '%s' "$s"
}

printf '== .artifacts/ files older than %s days\n' "$artifact_days"
if [ -d .artifacts ] && [ ! -L .artifacts ] && ! dir_is_in_worktree "$root/.artifacts"; then
  prune_paths=()
  if [ -e .artifacts/craft-gap-stack/implementation ]; then
    prune_paths+=(".artifacts/craft-gap-stack/implementation")
  fi
  if [ "$has_linked_worktree_under_artifacts" = 1 ]; then
    for w in "${worktrees[@]}"; do
      if [ "$w" = "$root" ]; then
        continue
      fi
      if [[ $w == "$root/.artifacts"/* ]]; then
        prune_paths+=("${w#"$root"/}")
      fi
    done
  fi
  artifact_prune_args=()
  if [ "${#prune_paths[@]}" -gt 0 ]; then
    artifact_prune_args+=("(")
    for ((pi = 0; pi < ${#prune_paths[@]}; pi++)); do
      if [ "$pi" -gt 0 ]; then
        artifact_prune_args+=("-o")
      fi
      artifact_prune_args+=("-path" "$(escape_find_path "${prune_paths[$pi]}")")
    done
    artifact_prune_args+=(")" "-prune" "-o")
  fi

  old_files=()
  exec {art_fd}< <(find -P .artifacts -mindepth 1 "${artifact_prune_args[@]}" -type f -mtime "+${artifact_days}" -print0 2>/dev/null)
  art_pid=$!
  while IFS= read -r -d '' f; do
    if [ "$has_linked_worktree_under_artifacts" = 1 ] && inside_worktree "$root/$f"; then
      continue
    fi
    kept_path "$f" && continue
    old_files+=("$f")
  done <&"$art_fd"
  exec {art_fd}<&-
  if ! wait "$art_pid"; then
    printf 'oma-cleanup: warning: find .artifacts failed; skipping .artifacts cleanup\n' >&2
    had_error=1
  elif [ "${#old_files[@]}" -gt 0 ]; then
    declare -A bucket_count=()
    for f in "${old_files[@]}"; do
      sub=${f#.artifacts/}
      if [[ $sub != */* ]]; then
        key=".artifacts"
      else
        d1=${sub%%/*}
        rest=${sub#*/}
        if [[ $rest == */* ]]; then
          d2=${rest%%/*}
          key=".artifacts/$d1/$d2"
        else
          key=".artifacts/$d1"
        fi
      fi
      bucket_count["$key"]=$(( ${bucket_count["$key"]:-0} + 1 ))
    done
    mapfile -d '' -t sorted_buckets < <(printf '%s\0' "${!bucket_count[@]}" | LC_ALL=C sort -z)
    wait "$!"
    verb="would delete"
    if [ "$apply" = 1 ]; then
      verb="delete"
    fi
    for key in "${sorted_buckets[@]}"; do
      pending=$((pending + 1))
      printf '%s: %d old file(s) under %s\n' "$verb" "${bucket_count["$key"]}" "$key"
    done
    if [ "$apply" = 1 ]; then
      if printf '%s\0' "${old_files[@]}" | xargs -0 rm -f --; then
        # Only clean ancestor directories of files deleted by this run, never
        # touching unrelated concurrent temp dirs, symlinks, worktrees, or keeps.
        declare -A cand_dirs=()
        for f in "${old_files[@]}"; do
          d=${f%/*}
          while [[ $d == .artifacts/* ]]; do
            if [ -n "${cand_dirs["$d"]:-}" ]; then
              break
            fi
            if [ -L "$d" ] || { [ "$has_linked_worktree_under_artifacts" = 1 ] && inside_worktree "$root/$d"; } || kept_path "$d"; then
              break
            fi
            cand_dirs["$d"]=1
            d=${d%/*}
          done
        done
        if [ "${#cand_dirs[@]}" -gt 0 ]; then
          printf '%s\0' "${!cand_dirs[@]}" | LC_ALL=C sort -zr | xargs -0 -r rmdir --ignore-fail-on-non-empty -- 2>/dev/null || true
        fi
      else
        printf 'oma-cleanup: warning: failed to remove some old .artifacts files\n' >&2
        had_error=1
      fi
    fi
  fi
fi

if [ "$apply" != 1 ]; then
  if [ "$pending" -eq 0 ]; then
    printf '(preview only; nothing to delete)\n'
  else
    printf '(preview only; re-run with --apply to delete)\n'
    if [ "$cli_keep_used" = 1 ]; then
      printf '(note: pass the same --keep flags with --apply, or add them to .oma-cleanup.keep)\n'
    fi
  fi
fi

if [ "$had_error" != 0 ]; then
  exit 1
fi
