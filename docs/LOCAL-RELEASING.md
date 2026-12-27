# Local Dual-Arch Release Runbook

> **Policy — Zero GitHub Actions for desktop CI or releases:** All desktop Cargo tests, dual-arch (`x86_64` + `aarch64`) glibc 2.35 release builds, ELF ABI checks, `gitleaks` scans, annotated tagging, and GitHub release uploads run **locally** on `hpeliteclient` (never on GitHub-hosted runners and never by adding or editing `.github/workflows/**`; untouched Blacksmith-only workflows under `.github/workflows/` are out of scope for desktop releases).

> **Release Gate Status (`0.7.x`):** Do **not** bump to `0.7.x`, create git tags, or publish a GitHub release until Michael's `m1pro16` rebrand commit lands on `origin/master` (`NEEDS-MICHAEL #31/#72`). Several in-tree URLs (`Cargo.toml`, `scripts/release.sh`, `scripts/install-remote.sh`, `src/app/updates.rs`, `crates/omadesign-ml/src/upscale/models.rs`, `src/ui/preferences.rs`, `src/ui/welcome/workspace.rs`, `site/src/site.ts`) still reference `michaelmonetized/omadesign` pending that rebrand commit, while the git remote `origin` is `HurleyUS/omadesign`.

---

## 1. Host Prerequisites & 5.7 GB RAM Discipline (`hpeliteclient`)

`hpeliteclient` has **~5.7 GB physical RAM** with **zram-only swap** (swapped pages still consume physical RAM) and a RAM-backed `/tmp` `tmpfs`. Never run two heavy Rust or release builds concurrently.

### Required tools on the release host

- **Rust & targets:** `cargo` (`--locked`), `rustc`, `clippy`, and installed `rustup` targets `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`.
- **Zig 0.16.0 (glibc 2.35 cross/native C/C++ + linker + archiver):**
  - `scripts/zig-cc`, `scripts/zig-ar`, and `scripts/zig-ranlib` resolve Zig **only** from `$ZIG`, then `~/.local/opt/zig-0.16.0/zig`, then `~/.local/opt/zig-x86_64-linux-0.16.0/zig` (they do **not** search `PATH`).
- **Strip tool (`scripts/release.sh` resolution order):**
  1. `${arch}-linux-gnu-strip` (`aarch64-linux-gnu-strip` / `x86_64-linux-gnu-strip`)
  2. `llvm-strip`
  3. `strip` (only when `uname -m == target_arch`)
  On `hpeliteclient` (`x86_64`), `aarch64-linux-gnu-strip` strips `aarch64` and `llvm-strip` strips `x86_64`.
- **Release & verification utilities:** `node`, `bash`, `sh`, `python3`, `curl` (cold ONNX Runtime fetch), `readelf`, `tar`, `sha256sum`, `gitleaks`, and authenticated `gh` (`gh auth status`).
- **Optional workstation tools:** `inkscape` + `rsvg-convert` are required only for the independent SVG type test (`FLEET_CI_REQUIRE_INKSCAPE=1`). `hpeliteclient` ships `rsvg-convert` without `inkscape`.

### Serialized execution & disk-backed scratch

- Always run `scripts/ci-local.sh` through `~/Projects/fleet-ci/run-ci.sh` (acquires `/tmp/fleet-ci-heavy.lock`, enforces RAM/swap/disk floors and cgroup v2 `MemoryHigh=2560M`/`MemoryMax=3200M`, and writes `0600` logs under `~/fleet-ci-logs/`).
- `scripts/release.sh` does **not** self-lock, cap `CARGO_BUILD_JOBS`, or override `TMPDIR` for `zig-cc`/`tar` (`.cargo/config.toml` `[env] TMPDIR` applies only to Cargo children). Wrap every `scripts/release.sh` invocation in `flock -o -w 600 /tmp/fleet-ci-heavy.lock nice -n 10`, cap `CARGO_BUILD_JOBS=2` (or `1` if `MemAvailable < 2560 MB`), and point `TMPDIR` at a disk-backed directory under `$HOME/.cache`.

---

## 2. How Hermetic Dual-Arch glibc 2.35 Builds Work

### Pinned Zig wrappers (`scripts/zig-*`)

Seven checked-in wrappers keep both architectures pinned to **glibc 2.35** (Ubuntu 22.04 / Asahi / Arch compatibility) without host binutils or glibc 2.44 leakage:

| Wrapper | Role |
| --- | --- |
| `scripts/zig-cc` | Core driver: requires `ZIG_GLIBC_TARGET`, invokes `zig ${ZIG_DRIVER:-cc} -target "$triple" -fno-sanitize=undefined`, strips conflicting `--target`/`-target`/`-fuse-ld=*`/`-B*/gcc-ld`/`--fix-cortex-a53-843419` while preserving `-target-feature` and `-target-cpu`. |
| `scripts/zig-cc-aarch64`, `scripts/zig-cxx-aarch64` | Unconditionally export `ZIG_GLIBC_TARGET=aarch64-linux-gnu.2.35` and `ZIG_DRIVER=cc` / `c++`. |
| `scripts/zig-cc-x86_64`, `scripts/zig-cxx-x86_64` | Unconditionally export `ZIG_GLIBC_TARGET=x86_64-linux-gnu.2.35` and `ZIG_DRIVER=cc` / `c++`. |
| `scripts/zig-ar`, `scripts/zig-ranlib` | Hermetic `zig ar` / `zig ranlib` so cross-arch static archives never rely on host binutils. |

`scripts/release.sh` also exports:
- `CARGO_PROFILE_RELEASE_LTO=false` (avoids LLVM LTO + `zig cc` lld plugin friction)
- `OMA_RAW_CXX_STDLIB=c++` (links Zig's static `libc++` for `crates/omadesign-libraw/build.rs` so the shipping `omadesign` binary has zero `libstdc++`, `GLIBCXX_*`, `CXXABI_*`, or `GCC_*` dynamic requirements)

### Pinned ML runtime & offline models (`scripts/prepare-ml-runtime.sh`)

- `scripts/prepare-ml-runtime.sh <aarch64|x86_64>` downloads ONNX Runtime `v1.28.0` over HTTPS TLS 1.2+ into `${CARGO_TARGET_DIR:-target}/ml-downloads/`, refuses symlinks, verifies exact SHA-256 before extraction, and atomically replaces the extracted runtime directory (`--no-same-owner --no-same-permissions`):
  - `onnxruntime-linux-aarch64-1.28.0.tgz` — `e15ff8b5d85afe6c144d97c6fd432254bf76a219daaf17658087d6ecb3e8f0bb`
  - `onnxruntime-linux-x64-1.28.0.tgz` — `a3e1b79d7bb1bf09696ce675f49e4064e6c81f6202b8225624fff0e93f8d6407`
- `scripts/release.sh` verifies both checked-in offline ONNX models via `sha256sum -c`:
  - `assets/models/u2netp.onnx` — `309c8469258dda742793dce0ebea8e6dd393174f89934733ecc8b14c76f4ddd8`
  - `assets/models/realesr-general-x4v3.onnx` — `74b0bf4bdad2868e256ef722980586b7ff1a8b2c9ba0b8e526498cd28acf5b80`

---

## 3. Step-by-Step Release Procedure

### Step 1 — Pre-release strict local CI (`fleet-ci` + `scripts/ci-local.sh`)

```bash
FLEET_CI_STRICT=1 CARGO_BUILD_JOBS=2 \
  ~/Projects/fleet-ci/run-ci.sh --no-pull --build-timeout 2700 ~/Projects/omadesign
```

- Omit `--no-pull` only on a clean branch tracking `origin/master`.
- Use `--build-timeout 2700` on cold builds or after workspace `Cargo.toml` lint/dependency rebuilds (warm runs typically finish in ~14 min; cold/lint rebuilds can take 20–28 min under cgroup throttling).
- **Strict mode vs opt-ins:** `FLEET_CI_STRICT=1` enforces R2 fail-closed policy (refuses `--skip-gitleaks` / `FLEET_CI_SKIP_GITLEAKS=1`, enforces workspace `forbid(unsafe_code)` + `deny(undocumented_unsafe_blocks)` + unconditional FFI `--tests -- -D warnings` clippy, runs all 11 workspace crate lib suites, Node suite/version/CI contract tests, and `O_NOFOLLOW | O_NONBLOCK` `gitleaks` scans). Optional host gates remain explicit opt-ins:
  - `FLEET_CI_REQUIRE_INKSCAPE=1` — fails if `inkscape` or `rsvg-convert` is missing (note: `run-ci.sh` forwards `FLEET_CI_*` and strips `OMADESIGN_CI_REQUIRE_INKSCAPE`, which is standalone-only).
  - `FLEET_CI_CLIPPY_DENY_WARNINGS=1` — passes `-- -D warnings` to the full workspace clippy stage (once pre-existing Rust 1.98 warnings across workspace crates, `src/ui/**`, and `vendor/oma-ui/**` are resolved).
- Optional installer smoke suite (not invoked by `ci-local.sh`; stages files inside ignored `.artifacts/`):
  ```bash
  bash ~/Projects/omadesign/scripts/test-installers.sh
  ```

### Step 2 — Version bump & commit (ONLY after `NEEDS-MICHAEL #31/#72` lands)

`scripts/version.mjs` is mode `0644` — always invoke it via `node`:

```bash
cd ~/Projects/omadesign
git fetch origin --tags
node scripts/version.mjs get

# Stable release (example — wait for Michael's m1pro16 rebrand commit first):
node scripts/version.mjs stable 0.7.0

# Or nightly prerelease (America/New_York date + 4-digit counter):
# node scripts/version.mjs nightly
```

- `scripts/version.mjs` updates **only**:
  - root `Cargo.toml` (`version`)
  - the root `omadesign` entry in `Cargo.lock`
  - `vendor/rust-notices/licenses.json` (`cargo_lock_sha256`, asserted by `credits_inventory_matches_lockfile_and_retains_full_notices`)
  - `site/src/release.ts` (`NIGHTLY_VERSION` for `nightly` only; `stable` leaves `RELEASE_VERSION` unchanged until post-publish)
- **Do not hand-edit `crates/*/Cargo.toml` versions** without refreshing `Cargo.lock` and `vendor/rust-notices/licenses.json` (`cargo build --locked` and the credits notice test will fail). All `crates/omadesign-*` manifests have `publish = false` and path dependencies; `omadesign-lcms` and `omadesign-libraw` intentionally remain independent.
- **Exact author & staged secret check:** `hpeliteclient`'s `~/.config/git/config` has `user.name = Michael C Hurley` (missing the period), which `~/Projects/fleet-ci/release-local.sh` rejects. Always pass `-c user.name="Michael C. Hurley"` and verify before pushing:

```bash
# For nightly bumps, also stage site/src/release.ts updated by version.mjs.
git add Cargo.toml Cargo.lock vendor/rust-notices/licenses.json
gitleaks git --staged --redact
git -c user.name="Michael C. Hurley" commit -m "chore(release): prepare v$(node scripts/version.mjs get)"
git log -1 --format='%h | %an | %cn | %s'
```

### Step 3 — Dual-arch glibc 2.35 build & packaging (`scripts/release.sh`)

Build both architectures (or one architecture at a time on tight RAM via `--arch x86_64` then `--arch aarch64`; `--package-only` and `--target-dir /abs/path` are also supported):

```bash
cd ~/Projects/omadesign
mkdir -p "$HOME/.cache/omadesign-release-tmp"
flock -o -w 600 /tmp/fleet-ci-heavy.lock \
  nice -n 10 env \
    TMPDIR="$HOME/.cache/omadesign-release-tmp" \
    CARGO_BUILD_JOBS=2 \
    sh scripts/release.sh --arch all
rm -rf "$HOME/.cache/omadesign-release-tmp"
```

For version `VERSION="$(node scripts/version.mjs get)"`, `scripts/release.sh` (plus `scripts/package-installer.sh`) produces **8 release files** in `dist/` alongside **4 unpacked staging directories**:

- `dist/omadesign-${VERSION}-x86_64-unknown-linux-gnu.tar.gz` + `.sha256`
- `dist/omadesign-${VERSION}-aarch64-unknown-linux-gnu.tar.gz` + `.sha256`
- `dist/omadesign-installer-${VERSION}-x86_64-linux.tar.gz` + `.sha256`
- `dist/omadesign-installer-${VERSION}-aarch64-linux.tar.gz` + `.sha256`

> **Glob warning:** Always select the exact 8 version-scoped files above when uploading. Never pass `dist/*.tar.gz*` (sweeps older versions sitting in `dist/`) and never pass `dist/omadesign-${VERSION}-*` (matches unpacked staging directories and fails `release-local.sh`).

### Step 4 — `LC_ALL=C readelf` ABI / RUNPATH Verification

`scripts/release.sh` enforces all of the following fail-closed checks automatically via `LC_ALL=C readelf` (works cross-arch on either host; note `docs/CONTRIBUTING.md` still mentions `objdump -T`, while `release.sh` uses `readelf`):

1. **Stripped `omadesign` executable (both architectures):**
   - `readelf -h`: `ELF64`, `2's complement, little endian`, machine strictly `AArch64` or `Advanced Micro Devices X86-64`.
   - `readelf --dynamic`: **zero** `RPATH` or `RUNPATH` entries; non-empty `DT_NEEDED` strictly within `{libc.so.6, libm.so.6, libdl.so.2, libpthread.so.0, librt.so.1, ld-linux-<arch>.so.*}`.
   - `readelf --version-info` (`.gnu.version_r`): **zero** `GLIBCXX_*`, `CXXABI_*`, or `GCC_*` symbol versions; every `GLIBC_*` version `<= 2.35` (rejects `GLIBC_2.35.1`, `GLIBC_2.36+`, and `GLIBC_PRIVATE`).
2. **Every bundled shared library under `lib/*.so*` (`lib/libonnxruntime.so.1` required):**
   - Symlinks must be sibling-only (no `/`, `.`, or `..`) and non-broken.
   - Regular `.so` files: matching `ELF64` little-endian arch; **zero** `RPATH`; any present `RUNPATH` must be strictly `[$ORIGIN]` (zero `RUNPATH` is also permitted); `DT_NEEDED` strictly within base glibc + `libstdc++.so.6` + `libgcc_s.so.1` + arch loader; `GLIBC <= 2.35`, `GLIBCXX <= 3.4.30`, `CXXABI <= 1.3.13` (Ubuntu 22.04 ceilings).
3. **Archive integrity:** `sha256sum -c` passes immediately after creating each `.tar.gz`.

Manual spot-check on a staged binary and bundled ONNX Runtime library:

```bash
VERSION="$(node scripts/version.mjs get)"
for triple in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  stage="dist/omadesign-${VERSION}-${triple}"
  echo "=== ${triple} ==="
  LC_ALL=C readelf -h "$stage/omadesign" | grep -E 'Class:|Data:|Machine:'
  LC_ALL=C readelf --dynamic "$stage/omadesign" | grep -E 'NEEDED|RPATH|RUNPATH'
  LC_ALL=C readelf --version-info "$stage/omadesign" | grep -oE '(GLIBC|GLIBCXX|CXXABI|GCC)_[0-9A-Za-z._]+' | LC_ALL=C sort -Vu
  LC_ALL=C readelf --dynamic "$stage/lib/libonnxruntime.so.1" | grep -E 'NEEDED|RPATH|RUNPATH'
done
```

### Step 5 — Archive-Deep `gitleaks` & Local Tag / Release Publish

#### Two verified `gitleaks` caveats on `HurleyUS/omadesign`

1. **Always pass `--unpushed-only` to `~/Projects/fleet-ci/release-local.sh`:** Full-history `gitleaks git` currently reports 19 historical `generic-api-key` matches across 4 legacy commits (`75a2647d`, `caeda653`, `d932cd49`, `3be7bd2e`). Passing `--unpushed-only` keeps fail-closed scanning active on `HEAD`, all unpushed commits (`HEAD --not --remotes`), and every staged release artifact while exiting `0` on clean commits.
2. **Verified depth-2 archive false positive on bundled `LibRaw-0.22.2.tar.gz`:** Every app tarball `omadesign-${VERSION}-${triple}.tar.gz` bundles `licenses/libraw/LibRaw-0.22.2.tar.gz` (SHA-256 `de86b035655accff8d4010f1a221fdf50d353cb7b1422ba26f14a0db92612cfa`, required by `scripts/install.sh` for CDDL compliance). Under `gitleaks dir --max-archive-depth 2 --ignore-gitleaks-allow`, gitleaks descends into the nested `LibRaw-0.22.2.tar.gz` and flags upstream `LibRaw-0.22.2/Changelog.txt:973` (`LIBRAW_WIN32_DLLDEFS`) as `generic-api-key`:
   - `dist/omadesign-installer-${VERSION}-*.tar.gz` passes `--max-archive-depth 2` with `0` leaks.
   - `dist/omadesign-${VERSION}-*.tar.gz` passes `--max-archive-depth 1` with `0` leaks, and fails `--max-archive-depth 2` solely on that pinned LibRaw changelog line.
   - **Pre-`0.7.x` follow-up in `~/Projects/fleet-ci/release-local.sh`:** Before running live `release-local.sh` on `omadesign-*.tar.gz`, add pinned nested-archive handling (or depth-1 + verified nested SHA-256 check) to `~/Projects/fleet-ci/release-local.sh`. Meanwhile, run the explicit depth-1 + pinned LibRaw SHA-256 verification below on every app tarball:

```bash
VERSION="$(node scripts/version.mjs get)"
TMP_SCAN="$(mktemp -d "$HOME/.cache/omadesign-gl-scan.XXXXXX")"
EMPTY_IGN="$TMP_SCAN/empty.gitleaksignore"
: > "$EMPTY_IGN"
for triple in x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  tarball="dist/omadesign-${VERSION}-${triple}.tar.gz"
  # 1) Verify every non-nested file inside the app tarball (depth 1):
  env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML TMPDIR="$TMP_SCAN" \
    gitleaks dir --max-archive-depth 1 --no-banner --no-color --redact \
    --ignore-gitleaks-allow --gitleaks-ignore-path "$EMPTY_IGN" -- "$tarball"
  # 2) Verify the nested LibRaw source archive matches the exact pinned upstream SHA-256:
  tar -xOf "$tarball" "omadesign-${VERSION}-${triple}/licenses/libraw/LibRaw-0.22.2.tar.gz" \
    | sha256sum | grep -q '^de86b035655accff8d4010f1a221fdf50d353cb7b1422ba26f14a0db92612cfa  -$'
done
# 3) Verify each installer tarball at full archive depth 2 (gitleaks dir accepts one path):
for arch in x86_64 aarch64; do
  env -u GITLEAKS_CONFIG -u GITLEAKS_CONFIG_TOML TMPDIR="$TMP_SCAN" \
    gitleaks dir --max-archive-depth 2 --no-banner --no-color --redact \
    --ignore-gitleaks-allow --gitleaks-ignore-path "$EMPTY_IGN" \
    -- "dist/omadesign-installer-${VERSION}-${arch}-linux.tar.gz"
done
rm -rf "$TMP_SCAN"
```

#### Dry-run, push, and live publish via `~/Projects/fleet-ci/release-local.sh`

- **Never pre-create lightweight tags** (`git tag vX.Y.Z` from older docs fails `release-local.sh`, which requires an annotated tag authored by `"Michael C. Hurley"`).
- **Include `.tar.gz.sha256` sidecars alongside `.tar.gz`:** Both `scripts/install-remote.sh` and the in-app updater (`src/app/updates.rs`) download `${NAME}.tar.gz.sha256` directly from GitHub Releases. `release-local.sh` also generates and attaches a consolidated `SHA256SUMS` (9 uploaded assets total).
- **Order matters:** `release-local.sh` pushes only `refs/tags/$TAG`, not the branch commit. Run `--dry-run` first, then `git push origin master`, then run live `release-local.sh`:

```bash
cd ~/Projects/omadesign
VERSION="$(node scripts/version.mjs get)"
ASSETS=(
  "dist/omadesign-${VERSION}-x86_64-unknown-linux-gnu.tar.gz"
  "dist/omadesign-${VERSION}-x86_64-unknown-linux-gnu.tar.gz.sha256"
  "dist/omadesign-${VERSION}-aarch64-unknown-linux-gnu.tar.gz"
  "dist/omadesign-${VERSION}-aarch64-unknown-linux-gnu.tar.gz.sha256"
  "dist/omadesign-installer-${VERSION}-x86_64-linux.tar.gz"
  "dist/omadesign-installer-${VERSION}-x86_64-linux.tar.gz.sha256"
  "dist/omadesign-installer-${VERSION}-aarch64-linux.tar.gz"
  "dist/omadesign-installer-${VERSION}-aarch64-linux.tar.gz.sha256"
)

# 1. Dry-run (validates clean tree, "Michael C. Hurley" author on HEAD + unpushed,
#    gitleaks, archive member denylist, and SHA256SUMS without tagging or calling gh):
~/Projects/fleet-ci/release-local.sh --dry-run --unpushed-only \
  --repo-dir ~/Projects/omadesign --repo HurleyUS/omadesign \
  "v${VERSION}" "${ASSETS[@]}"

# 2. Push the release-prep commit to origin/master:
git push origin master

# 3. Live release (creates annotated tag v${VERSION} authored by "Michael C. Hurley",
#    pushes refs/tags/v${VERSION}, and runs gh release create / upload --verify-tag;
#    add --notes-file "docs/releases/${VERSION}.md" when release notes exist, or
#    --prerelease for routine nightlies, or --clobber when re-uploading assets):
~/Projects/fleet-ci/release-local.sh --unpushed-only \
  --repo-dir ~/Projects/omadesign --repo HurleyUS/omadesign \
  "v${VERSION}" "${ASSETS[@]}"
```

---

## 4. Post-Release Verification & Hygiene

1. **Confirm release assets on GitHub:**
   ```bash
   gh release view "v${VERSION}" --repo HurleyUS/omadesign
   ```
2. **Clean temporary release & CI scratch safely:**
   - **Warning on `scripts/oma-cleanup.sh`:** `scripts/oma-cleanup.sh` keeps the newest `OMA_CLEANUP_DIST_KEEP=3` versions in `dist/` using `sort -V`. If legacy `dist/omadesign-1.0.x` artifacts are present on disk, `1.0.2..1.0.4` sort *higher* than `0.6.10`/`0.7.x`, so `--apply` would delete `0.6.10`/`0.7.x` unless you remove the stale `1.0.x` entries or pass `--keep` first. Always preview without `--apply`:
     ```bash
     bash ~/Projects/omadesign/scripts/oma-cleanup.sh
     ```
   - Verify `~/.cache/fleet-ci/work` is empty and the checkout is clean on `origin/master`:
     ```bash
     ls -la ~/.cache/fleet-ci/work
     git -C ~/Projects/omadesign status -sb
     ```
