# Build speed

Findings and changes from the 2026-10-23 build audit (#486). For worktree, `target/`, `dist/`, and `.artifacts/` cleanup from the same audit, see [docs/cleanup.md](cleanup.md).

## Done

| Change | Where | Effect |
| --- | --- | --- |
| `debug = "line-tables-only"` for dev and test | `Cargo.toml` | Clean builds 15% faster, core-file rebuilds 19% faster, target dir 44% smaller (8.8 GB to 4.9 GB). Panics and backtraces still show file:line. |
| aarch64 links use the rust-lld bundled with rustup | `.cargo/config.toml`, `scripts/aarch64-lld-cc` | `touch src/qa_env.rs && cargo test --lib --no-run` on m1pro16: GNU ld 26.0 s / 25.2 s, lld 13.7 s / 13.0 s / 13.0 s (about 2x). |
| LibRaw `*_ph.cpp` placeholder stubs are no longer compiled | `crates/omadesign-libraw/build.rs` | Removes duplicate placeholder symbols and their compile time. |
| `brush_qa` compile fix (later retired) | `src/bin/brush_qa.rs` (fixed in `9031f7d`, retired in `9d56fc1`) | Unblocked `cargo build --bins` during the audit; the replay binary was subsequently removed. |
| Cargo workspace with native bridges and 7 pure-Rust domain crates | `Cargo.toml`, `crates/omadesign-{lcms,libraw,core,scene3d,ml,engine,plugins,clipboard,content}` | Little CMS, LibRaw, core primitives, 3D scene rendering, ML (`ort`), the headless engine, Lua plugins (`mlua`), native clipboard (`arboard`/`x11rb`), and content libraries build as separate workspace crates, cutting root `omadesign` LOC roughly in half and caching domain builds apart from UI/app edits. Pure-Rust crates forbid `unsafe`; `unsafe` lives only in `omadesign-lcms` and `omadesign-libraw`. |

### Linker wrapper

`scripts/aarch64-lld-cc` runs `aarch64-linux-gnu-gcc -fuse-ld=lld -B<sysroot>/lib/rustlib/aarch64-unknown-linux-gnu/bin/gcc-ld`.
No system mold or lld is needed. The wrapper falls back to GNU ld when the bundled lld is missing.
Set `OMA_LINKER_GNU_LD=1` to force GNU ld, for example to compare timings. `OMA_AARCH64_CC` overrides the gcc driver.
x86_64 is unchanged because it already uses a fast linker.

## Workspace layout

The workspace comprises 11 crates (10 explicit `[workspace] members` plus `vendor/affinity` joined by path):

- `.` is the `omadesign` application crate (lib re-exporting workspace domains, desktop UI, `app/`, `omadesign` and QA binaries).
- `crates/omadesign-lcms` compiles `vendor/lcms2` and owns the `Profile` and `Transform` handles.
- `crates/omadesign-libraw` compiles `vendor/libraw` and `crates/omadesign-libraw/src/bridge.cpp`, and exposes `decode` with a `Host` trait for cancellation, progress and memory admission.
- `crates/omadesign-core` holds foundational primitives (`id`, `resources`, `color`, `palette`, `tools`, `atomic_io`, `preset_file`, `selection_space`, and dev-only `test_support`).
- `crates/omadesign-scene3d` owns 3D model import, scene composition, animation, and software rendering.
- `crates/omadesign-ml` isolates ONNX Runtime (`ort`), background removal, and upscaling.
- `crates/omadesign-engine` owns the headless document, vector geometry, typography, layout, compositing, motion, interchange, photo, brushes, and brand engine (zero `eframe`/`egui`/`rfd`/`mlua`/`arboard` dependencies).
- `crates/omadesign-plugins` isolates the sandboxed Lua 5.4 (`mlua`) extension runtime, CLI, and installer.
- `crates/omadesign-clipboard` isolates native OS clipboard (`arboard`, Wayland/X11) and rich type-style clipboard transport.
- `crates/omadesign-content` holds starter templates, layout demos, presets, icon shape browser, and Google Fonts catalog.
- `vendor/affinity` (`omadesign-affinity`) is automatically included by Cargo as a workspace member because `omadesign-engine` depends on it by path (verified with `cargo metadata --no-deps`), so `--workspace` also runs its tests. The patched upstream crates in `vendor/` (eframe, egui-winit, winit, resvg, usvg) are not members and build only as dependencies.

Run the suite across the workspace with `cargo test --workspace --lib`.

## COMPUTE WINS (2026-12-26)

| Change | Where | Effect |
| --- | --- | --- |
| `--help` / `-h` exit without a window | `src/cli.rs`, `src/main.rs` | Installed `omadesign --help` with `WAYLAND_DISPLAY=wayland-1` stayed running until killed (timeout 3 s, rc 124). After this change it prints usage and exits 0 in about 10 ms, with or without a display. |

## TOOL CALL WINS (2026-12-26)

Audited 33,939 historical agent tool calls across 258 Omadesign T3 threads (186.71 hr total wait; 5.39 hr across 7,167 calls after the 2026-10-23 workspace split).

| Change | Where | Effect |
| --- | --- | --- |
| Batch git reads (`cat-file --batch` / `--batch-check`), cache node binary SHA-256 by stat, reuse base synthetic git repos in `os.tmpdir()` with `core.fsync=none` | `scripts/suite/{producer-evidence,raw-evidence,contract}.mjs`, `scripts/suite/{producer-evidence,raw-evidence,evidence}.test.mjs` | All 4 suite test files (`node --test scripts/suite/*.test.mjs`): **261.5 s -> 7.0 s** (~37x faster, 22/22 pass; `producer-evidence.test.mjs` 217.3 s -> 6.3 s, `raw-evidence.test.mjs` 36.3 s -> 0.79 s). |
| Batch durable journal appends in `Catalog::import_folder` (up to 256 entries / 512 KiB per `fdatasync`) + zero-clone `encode_record_from` | `crates/omadesign-engine/src/photo/catalog.rs` | Cuts 10,001-photo import from 10,001 individual `open+write+fdatasync` calls to ~40 (**250x fewer fsyncs**); `photo::catalog::tests::` dropped from **>190 s -> 53.9 s** (>3.5x faster even at load avg 68; 13/13 pass) and speeds up production folder imports. |
| Switch site typecheck from `tsc` to `tsgo` (`@typescript/native-preview`) | `site/package.json`, `site/bun.lock` | `bun run typecheck`: **79.2 s cold / 39.5 s warm -> 4.6 s** (8.5x-17.1x faster, 0 errors; `typecheck:tsc` retained). |
| Reuse template git repo + 4-way concurrency in `serialized-cargo.test.mjs`, `core.fsync=none` in `oma-cleanup.test.mjs`, skip `mise` shim in `ci-local.test.mjs`, move `suite-contract.yml` off GitHub-hosted `ubuntu-latest` to Blacksmith | `scripts/{serialized-cargo,oma-cleanup,ci-local}.test.mjs`, `.github/workflows/suite-contract.yml` | `serialized-cargo.test.mjs` 27.6 s -> 20.3 s (15/15), `oma-cleanup.test.mjs` 15.8 s -> 11.9 s, `ci-local.test.mjs` fixed and passing (16/16); zero GitHub-hosted runners remain. |
| System `ld.lld` fallback in `scripts/aarch64-lld-cc` when rustup `gcc-ld/` is absent | `scripts/aarch64-lld-cc` | Prevents silent GNU `ld` fallback on distro toolchains (e.g. Arch Linux `sysroot=/usr`) where `/usr/bin/ld.lld` is installed. |

## Not done yet

- **Further split `omadesign-engine` if needed.** The initial 11-crate split cut root `omadesign` roughly in half and isolated C/C++ FFI, `ort`, `mlua`, `arboard`, 3D, and content crates from UI edits; subdividing `omadesign-engine` further is optional future work.
- **Opt-in weekly cleanup timer on `m1pro16`.** After reviewing a preview of the real worktree set and adding any keepers to `.oma-cleanup.keep`, enable `oma-cleanup.timer` via `scripts/install-cleanup-timer.sh` (see [docs/cleanup.md](cleanup.md)).
