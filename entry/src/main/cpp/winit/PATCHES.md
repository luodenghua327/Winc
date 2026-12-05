# winit fork (0.30.13) — OHOS 补丁清单

基线：winit 0.30.13（crates.io，来源 rsproxy.cn registry 缓存，与 `Winc-dev/Cargo.lock` 锁定版本一致）。
本 fork 为 Winc 鸿蒙 PC 移植 P1 维护，目标：新增 `platform_impl/ohos` 平台后端，公共 API 与上游 0.30.13 完全一致（winc-app 零感知）。

## 补丁纪律

- 所有改动收敛在 `src/platform_impl/ohos/`（新增目录）+ 最小必要的构建门控（`src/platform_impl/mod.rs` 的 cfg 分派、`Cargo.toml` 依赖门控）。
- 每处对上游文件的改动在下表登记（文件 + 位置 + 目的），保持可 rebase。
- 禁止改动公共 API 语义。

## 改动登记

| # | 文件 | 位置 | 改动 | 目的 | 任务 |
| --- | --- | --- | --- | --- | --- |
| 1 | build.rs | `cfg_aliases!` 表 | 新增别名 `ohos_platform: { all(unix, target_env = "ohos") }`；`free_unix` 定义改为 `all(unix, not(any(target_os = "macos", target_os = "android", target_os = "ios", target_env = "ohos")))`（原为不含 `target_env = "ohos"` 排除项，ohos 是 linux 目标但无 x11/wayland 栈） | 别名挂载 + 防止 ohos 走 free_unix 门控 | T008 |
| 2 | src/platform_impl/mod.rs | 平台分派（文件头） | `#[cfg(ohos_platform)] mod ohos; #[cfg(ohos_platform)] use ohos as platform;`；compile_error 门扩展 `not(ohos_platform)` | 后端挂载 | T008 |
| 3 | src/platform_impl/ohos/mod.rs | 新增（~860 行） | android 模式的 OHOS 后端：全局 `EVENT_QUEUE: Mutex<VecDeque<InjectedEvent>>` + `QUEUE_CVAR`（PoisonError::into_inner）、`REDRAW_REQUESTED/WINDOW_SIZE/SCALE_FACTOR/FOCUSED/IME_ALLOWED/IME_CURSOR_AREA/NATIVE_WINDOW(AtomicPtr)` 原子态；注入 API `inject_resumed/suspended/resized/scale_factor/focused/close_requested/keyboard_event/mouse_input/mouse_wheel/cursor_moved/touch/attach_native_window/detach_native_window/...` + `MODIFIER_CTRL=1/SHIFT=2/ALT=4/SUPER=8` 位常量；EventLoop run/run_on_demand/pump_events + user-event mpsc + Condvar 唤醒；`sync_modifiers` 产生 ModifiersChanged；`build_key_event`（Shift XOR CapsLock、text=`logical_key.to_text()`）；KeyEventExtra `{ text_with_all_modifiers, key_without_modifiers }`（modifier_supplement 消费）；rwh_06 `RawWindowHandle::OhosNdk`/`RawDisplayHandle::Ohos`；rwh_05 无 OHOS 类型故无对应臂 | OHOS 事件层 + C ABI 注入面 | T008 |
| 4 | src/platform_impl/ohos/keycodes.rs | 新增 | `map_keycode(i32) -> MappedKey`：SDK `native_xcomponent_key_event.h` 全 keycode 表（字母 2017–2042、数字 2000–2009、小键盘 2103–2112、F1–F12 2090–2101、F13–F24 2816–2827、修饰键对、JIS 键、音量等）；未知码 → `PhysicalKey::Unidentified(NativeKeyCode::Unidentified)`；注意 kbks 把 Meta 命名为 `KeyCode::SuperLeft/SuperRight`（keyboard.rs:288 注） | 键盘映射 | T008 |
| 5 | src/platform/ohos.rs | 新增 | `pub use crate::platform_impl::{注入 fns（含 detach_native_window）, MODIFIER_*}` 供 winc-ohos cdylib 与 C++ 桥调用；doc 注明 P1 仅 C ABI 注入消费 | 对外注入接口 | T008 |
| 6 | src/platform/mod.rs | `#[cfg(docsrs)] pub mod ohos;` 门（android 下方） | `#[cfg(ohos_platform)] pub mod ohos;`（**不带 docsrs**：ohos 模块 re-export 后端专属项，无 doc stub，docsrs 构建不含 ohos_platform） | platform::ohos 挂载 | T008 |
| 7 | src/platform/mod.rs | `run_on_demand`/`pump_events`/`modifier_supplement` 的 cfg 门 | 三处 `all(not(any(ios_platform, android_platform, web_platform, ...)), ...)` 门追加 `not(ohos_platform)` | 通用逻辑不适用于 ohos 后端 | T008 |
| 8 | src/platform_impl/ohos/mod.rs | `poll_events_with_timeout`（阻塞段重构） | `ControlFlow::Wait` 且无队列/无重绘/无用户事件时改为 `QUEUE_CVAR.wait(guard)` 无限期阻塞（原实现 `timeout=None` 直接跳过等待 → 死循环空转）；所有唤醒源（`push_event`/`EventLoopProxy::send_event`/`request_redraw`）都 `notify_all`，无丢失唤醒 | 真机观测：winc-app 线程在空闲起始页即 100% CPU 空转（state R，utime ~100%/s） | T013 |
| 9 | src/platform_impl/ohos/mod.rs | `inject_ime_commit`/`inject_ime_delete_left`（`is_ime_allowed` 旁新增） | IME 桥回向注入（US5/T024 框架通道）：`inject_ime_commit(String)` 直推 `InjectedEvent::Ime(Ime::Commit)`；`inject_ime_delete_left(u32)` 每字符合成一对 BACKSPACE（keycode 2055）按下/抬起重用 `InjectedEvent::Keyboard`（上限 32），分别喂 winc-app 既有 `on_ime` Commit 插入路径与退格键路径 | 系统输入法框架 `on('insertText')`/`on('deleteLeft')` → winc 事件 | T024 |
| 10 | src/platform/ohos.rs | re-export 表 | 追加 `inject_ime_commit`/`inject_ime_delete_left`；IME 桥 doc 段更新为框架通道实际形态 | winc-ohos 胶水层经 `winit::platform::ohos` 消费注入 | T024 |
| 11 | src/platform_impl/ohos/mod.rs | `inject_ime_enter`（`inject_ime_delete_left` 旁新增） | IME 桥回向注入（US7/T027 框架通道）：`inject_ime_enter()` 合成一对 ENTER（keycode 2054）按下/抬起重用 `InjectedEvent::Keyboard`，喂 winc-app 既有回车键路径（palette 执行 / 搜索对话框运行 / 编辑器换行） | 系统输入法框架在输入连接存活时吞掉硬件回车，以 `on('sendFunctionKey')` 回调转投（真机 T027 实证：palette 中按 ENTER 只到 sendFunctionKey，winc 无键事件） | T027 |
| 12 | src/platform/ohos.rs | re-export 表 | 追加 `inject_ime_enter`；doc 段补 `on('sendFunctionKey')` | winc-ohos 胶水层经 `winit::platform::ohos` 消费注入 | T027 |

### 未改动（有意保留）

- `Cargo.toml`：ohos 后端仅用 std + smol_str（已在依赖中），无需新增依赖（登记表第 1 行的"如需要"未发生）。
- `src/`（公共 API 语义）、`docs/`、`examples/`、`tests/` 上游原样；`.cargo-ok`/`.cargo_vcs_info.json`/`Cargo.toml.orig` 为 registry 解包副产物。
- dev-dependencies / 其他平台后端零改动：host（windows/macos/linux）构建走原 cfg 分支不受影响。

## 验证

- `cargo check --target aarch64-unknown-linux-ohos --no-default-features --features rwh_06`：零错误（仅 cfg_aliases 宏上游自带 warning）。
- 顶层 winc 工作区 `cargo build --target aarch64-unknown-linux-ohos --release`：随 winc-app 全闭包编译通过（T007）。
