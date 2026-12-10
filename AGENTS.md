# AGENTS.md

Winc (Rust code editor, GPL-3.0) ported to HarmonyOS PC. ArkTS thin shell + Rust via XComponent.
Target: API 26, `deviceTypes: ["2in1"]` only. Bundle: `com.example.myapplication`.

## Commands

- `devecocli build` — full build. Runs CMake, which **automatically runs `cargo build --release`** for the Rust cdylib (incremental ~1-2s). Rust is rebuilt on every CMake build on purpose (avoids stale `.so`).
- `devecocli check arkts <files.ets>` — ArkTS strict-mode lint. Run once before build.
- `devecocli run --skip-build` — deploy to device (build must succeed first).
- Rust only: `cargo build --target aarch64-unknown-linux-ohos --release` in `entry/src/main/cpp/winc-ohos/`.

## Testing

- `scripts/check-static.ps1` — host-side static gate runner (hygiene / patches-audit / cargo-check-forks). `-All` adds post-build gates (soname / timestamp-chain), `-WithTests` adds the forks' host unit tests. Exit 0 = all green.
- Fork host unit tests (Windows): `cargo test -p winc-app --lib` in `entry/src/main/cpp/winc/` (~1002 tests, incl. pick slot + keymap); `cargo test --lib` in `entry/src/main/cpp/winit/` (23 tests: OHOS keycodes 9 + backend 9 + upstream 5). Gates relaxed via `any(..., test)` only — registered in both PATCHES.md.
- Real-device scenario scripts: `scripts/device/*.ps1` (smoke / ime-race / stuck-modifier / resize-stress / pick-lifecycle / truncation), driven by hdc + uinput. Arm64 real device only; wireless port changes per session (`-Target ip:port`).
- Evidence lands in `docs/tests/evidence/<yyyyMMdd-HHmmss>-<scenario>/` (git-ignored). Scenario assertions go to `result.json`; curated conclusions belong in `docs/`.
- Known-defect baselines (FAIL is expected, not a regression): `stuck-modifier.ps1` (no modifier reset on focus steal), `truncation.ps1` (NAPI `char[4096]` truncation, evidence-only). See `scripts/README.md`.

## Architecture

Startup/render chain (do not restructure without reading the docs):

`Index.ets` (only page; XComponent + Picker/IME bridges, ~250ms polling loops)
→ `libentry.so` (C++ NAPI: `napi_init.cpp`, `xcomp.cpp` — surface/keyboard/mouse/touch callbacks)
→ `libwinc_ohos.so` (Rust cdylib glue, `entry/src/main/cpp/winc-ohos/`)
→ winc-app event loop on a dedicated Rust thread.

Key directories under `entry/src/main/cpp/`:

- `winc/` — vendored Winc upstream crates (GPL). Every source change is registered in `winc/PATCHES.md`; keep that file updated when patching.
- `winit/` — winit 0.30.13 fork with a fully new OHOS backend (`platform_impl/ohos`, pure additions). Changes tracked in `winit/PATCHES.md`.
- `cpui-render/` — fork with OHOS offscreen render path (registry-style patches, see its PATCHES.md).
- `Winc-dev/` (repo root) — read-only upstream clone. **Never modify.**

Docs in `docs/` are historical evidence (screenshots, hilog captures, milestone conclusions): `P0-结论.md`, `P1-结论.md`, `P1-进度.md`, `交接文档-转Windows开发.md`. Feature spec: `spec/winc-p1-mvp/`.

## Build/toolchain gotchas

- **Hardcoded path**: Rust linker = `D:/DevEco Studio/sdk/default/openharmony/native/llvm/bin/clang.exe` (set in `winc-ohos/.cargo/config.toml`). Different DevEco install path → update it.
- crates.io is replaced by the rsproxy.cn sparse mirror (same config file).
- Dual ABI: `arm64-v8a` (real device) ↔ `aarch64-unknown-linux-ohos`, `x86_64` (emulator) ↔ `x86_64-unknown-linux-ohos`; CMake picks the triple from `OHOS_ARCH`. Both targets must be installed via rustup (toolchain 1.99.1).
- Fresh environment: the ninja graph needs `libwinc_ohos.so` present — run cargo once manually (or let the build's cargo target produce it) before a clean CMake configure succeeds.
- Signing config is in `build-profile.json5` (machine-local cert paths). On `error:install sign info inconsistent`, uninstall the old app first.

## Device verification

- **The x86_64 emulator does not render the app (pure black) — verify on a real device only** (MateBook Pro S, connected via wireless debugging: `hdc tconn <ip>:<port>`; port shown on the device, changes per session).
- hilog domain whitelist silently drops logs: pass `-Q domainverifyoff`. hilog buffer rotates fast — stream to a file for evidence.
- Never try to exec self-downloaded ELF binaries on the device (SELinux W^X blocks it; only `.so` inside an installed HAP loads). This was exhaustively tested — don't retry.
- Device clock drifts ~1.8s from host; correct the offset before cross-referencing timelines.

## Conventions

- `.ets` files follow ArkTS strict mode: no `any`/`as`, explicit types on object literals, V1/V2 state decorators never mixed. Details in existing code comments (Chinese).
- Fork patching discipline: winit = pure additions; winc = cfg gating (`target_env = "ohos"`); cpui-render = registered edits. All three forks must stay rebaseable against upstream.
- GPL-3.0: Winc-derived code is internal-only; do not set up distribution without source-disclosure handling.
