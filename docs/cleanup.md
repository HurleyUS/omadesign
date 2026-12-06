# Worktree, target and artifact cleanup

`scripts/oma-cleanup.sh` frees disk space from finished work. It **only previews by default**. Nothing is deleted unless you pass `--apply`.

```sh
scripts/oma-cleanup.sh                 # preview
scripts/oma-cleanup.sh --keep '*qa-*'  # preview, also protecting matching paths/branches
scripts/oma-cleanup.sh --apply         # delete what the preview lists
```

For build-speed configuration from the same `#486` audit, see [docs/build-speed.md](build-speed.md).

## What it removes

- Linked worktrees and local branches already merged into `origin/master` (falling back to local `master` when `origin/master` does not exist), including rebase and squash merges (detected with `git cherry` and an ephemeral-object squash probe that leaves zero loose objects in `.git/objects/`). Stale registrations whose directories are missing and past Git's 1-hour expiry grace window are pruned once with `git worktree prune --expire=1.hour.ago` when no protected unlocked worktree is missing.
- `target/` directories in *other* linked worktrees with nothing newer than 14 days (never the main checkout or the invoking worktree).
- `dist/` builds beyond the newest 3 versions, covering both `omadesign-<version>-*` and `omadesign-installer-<version>-*` archives, directories, and checksums. Prereleases (`alpha`, `beta`, `rc`) sort before their matching stable release, while Omadesign dated `nightly` builds sort after their base stable release (matching `scripts/version.mjs`). Entries are matched by exact parsed version so pruning `0.6.3` never deletes `0.6.3-nightly.*`, and non-versioned `omadesign-*` files are left alone.
- `.artifacts/` files older than 14 days, summarized per directory. Under `--apply`, empty ancestor directories of files deleted by that run are removed without touching unrelated directories.

## What it never touches

- `master`, `main`, `wip/*`, the main checkout, and the invoking worktree (including both checkouts' current branches and `target/` directories).
- Locked worktrees (including their checked-out branches and `target/` directories) and worktrees in the middle of a Git operation (`rebase`, `bisect`, `merge`, `cherry-pick`, `revert`, or `sequencer`), along with any branch being rebased or bisected.
- Worktrees containing a nested registered worktree, worktrees with an active `.cargo-lock`, symlinked `target/`, `dist/`, or `.artifacts/` roots, and `target/` directories with an active `.cargo-lock` or on a protected branch.
- Worktrees with uncommitted, staged, or untracked changes, worktrees holding ignored local files outside rebuildable output (`target/`, `dist/`, `node_modules/`, `site/node_modules/`, `remotion/node_modules/`, `.artifacts/`, `.test-scratch/`), and worktrees whose `.artifacts/` or `dist/` contains protected paths. Examples of preserved ignored files are `.env*`, `.vercel/`, `.qa-runs/`, and browser profiles.
- Files and empty directories inside a registered worktree (some live under `.artifacts/`).
- Anything under `.artifacts/craft-gap-stack/implementation` (permanently preserved regardless of age).
- Remote branches.
- Anything matched by `--keep GLOB` or `.oma-cleanup.keep` at the main repo root (applies across worktrees, branches, `target/`, `dist/`, and `.artifacts/`).

Note: clean detached-HEAD linked worktrees whose commit is an ancestor of `origin/master` (such as a `scripts/serialized-cargo.mjs` canonical build worktree or a freshly created zero-commit worktree) count as merged. Lock them (`git worktree lock`) or add them to `.oma-cleanup.keep` if you want to keep them across `--apply` runs.

## Artifacts note

- Repo-local `.artifacts/` is gitignored and holds local-only test scratch, installer test runs (`scripts/test-installers.sh`), suite plans (`scripts/qualify-suite.mjs`), and local qualification receipts.
- Standalone folders outside the checkout (such as an external artifacts directory or `/artifacts/`) are never scanned or touched by `scripts/oma-cleanup.sh`.
- Files under repo-local `.artifacts/` default to a 14-day retention window (`OMA_CLEANUP_ARTIFACT_DAYS`), except `.artifacts/craft-gap-stack/implementation` (including its RAW camera evidence), which is always kept regardless of age, and any registered linked worktree or keep-rule match under `.artifacts/`.
- Under `--apply`, only ancestor directories of files deleted in that run are candidates for `rmdir`, so concurrent test runs creating fresh temp directories under `.artifacts/` are not disturbed.

## Options and environment variables

- `--apply`: execute deletions listed by preview (guarded with non-blocking `flock` on `<git-common-dir>/oma-cleanup.lock` when `flock` is available; overlapping `--apply` runs skip and exit `0`).
- `--keep GLOB` / `--keep=GLOB`: repeatable protection glob for a single run. Pass the same `--keep` flags again with `--apply`, or persist them in `.oma-cleanup.keep` at the main repo root (one glob per line; blank lines and `#` comments are ignored; bare directory paths protect nested files and subdirectories without matching prefix-colliding siblings).
- `-h` / `--help`: print plain-text usage to stdout and exit `0`.
- `OMA_CLEANUP_ARTIFACT_DAYS` (default `14`), `OMA_CLEANUP_TARGET_DAYS` (default `14`), and `OMA_CLEANUP_DIST_KEEP` (default `3`): must be non-negative integers (`0`..`999999999`) without leading zeros. Invalid CLI options or environment values print a plain-text diagnostic to stderr and exit `2`.
- Output uses plain-text status prefixes (`would delete:`, `delete:`, `keep (...):`) without ANSI color escapes.

## Automation

- `scripts/release.sh` prints a preview at the end of every release without deleting anything.
- `scripts/install-cleanup-timer.sh [CHECKOUT]` installs `scripts/systemd/oma-cleanup.service` and `scripts/systemd/oma-cleanup.timer` as a weekly systemd user timer that runs `--apply`, and copies `scripts/oma-cleanup.sh` to `${XDG_DATA_HOME:-$HOME/.local/share}/omadesign/oma-cleanup.sh` so the timer stays independent of whichever branch the main checkout currently has checked out. Remove everything with `scripts/install-cleanup-timer.sh --uninstall`.
- Because the timer runs that installed copy, updating `scripts/oma-cleanup.sh` in Git does not update an already-installed timer until you re-run `scripts/install-cleanup-timer.sh`.
- The timer is **opt-in and not installed automatically** (and not enabled on `m1pro16` yet). Because it runs `--apply`, review a preview of your real checkout and add any keepers to `.oma-cleanup.keep` before enabling it.

## Verification

Run the automated end-to-end test suite (uses isolated temporary Git repositories and a stubbed `systemctl`, leaving your real checkout and host systemd untouched):

```sh
node --test scripts/oma-cleanup.test.mjs
```

Against a real checkout, always review `scripts/oma-cleanup.sh` in preview mode first before running `--apply`.
