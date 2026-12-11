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
| 13 | src/platform_impl/mod.rs | 平台分派（文件头，P1 测试批次 2026-12-10） | `mod ohos;` 门扩为 `any(ohos_platform, all(test, windows_platform))`；`mod windows;` 与 `use windows as platform;` 改 `all(windows_platform, not(test))`；新增 `#[cfg(all(test, windows_platform))] use ohos as platform;` | 宿主单元测试批次：根包装类型（`event::DeviceId`/`window::WindowId`/`KeyEventExtra`/`CustomCursor`）绑定 `platform_impl::platform`，后端作为旁挂模块与另一活动后端并存无法通过类型检查；宿主 `cargo test` 时把 OHOS 后端别名为 `platform` 并 cfg 掉 windows 后端。仅 `test` cfg 变化，正常宿主构建与 aarch64-ohos 目标不受影响 | 测试批次 |
| 14 | src/platform/mod.rs | 模块门（P1 测试批次 2026-12-10） | `pub mod ohos;` 门扩为 `any(ohos_platform, all(test, windows_platform))`；`pub mod windows;` 改 `any(all(windows_platform, not(test)), docsrs)`；`pub mod scancode;` 的 windows 臂改 `all(windows_platform, not(test))` | 配合登记 #13：`platform/windows.rs` 依赖 windows 后端（`platform_impl::WinIcon`、后端 `Window` 方法），`scancode.rs` 依赖后端 scancode 转换 fn，须随 windows 后端一并 cfg 掉；ohos 模块门扩展使注入入口在测试构建公开可达（消 dead_code 告警） | 测试批次 |
| 15 | src/platform_impl/ohos/keycodes.rs | 新增 `#[cfg(test)] mod tests` | 键码表测试 9 个：字母 2017–2042 连续块+边界（2043 逗号）、数字 2000–2009+US shift 行、小键盘 2103–2112+专用键（2113/2114/2115/2116/2117/2119/2102）、F1–F12 2090–2101 与 F13–F24 2816–2827、修饰键左右侧（2047/2048/2072/2073/2045/2046/2076/2077/2074/2075）、命名键（DPAD 方向键 2012–2015 等）、US 标点全表、未知码（9999/0/-1）→ `PhysicalKey::Unidentified` | 键码映射回归（xcomp.cpp 直传原始 OH_NativeXComponent_KeyCode） | 测试批次 |
| 16 | src/platform_impl/ohos/mod.rs | 新增 `#[cfg(test)] mod tests` | 后端行为测试 9 个：`modifiers_from_bits` 四位映射；注入 FIFO 排空顺序（resized→focused→close）；`send_event`/注入唤醒阻塞中的 pump（`QUEUE_CVAR`，elapsed<5s 断言）；ime `delete_left` 成对+32 上限、`ime_enter` 成对（keycode 2055/2054）；`build_key_event` Shift XOR CapsLock（字母四象限、逗号忽略 caps、release 无 text）；8 线程 × 250 并发注入+用户事件全量投递（各 2000）；`inject_resized` 立即更新 `WINDOW_SIZE`（先于排空，启动契约）；redraw 仅 `running` 时投递（挂起请求在 Resumed 后同轮次补发）。触碰模块静态（EVENT_QUEUE 等）的测试经 `TEST_LOCK: Mutex<()>` 串行，各测试开头 `lock_queue().clear()` 防污染 | 事件层/IME 桥/并发/启动契约回归 | 测试批次 |
| 17 | src/platform_impl/ohos/mod.rs | `InjectedEvent::Modifiers(ModifiersState)` 变体、`inject_modifiers(u32)`（`inject_cursor_moved` 之后）、`dispatch_injected` 新分支（`sync_modifiers` 后 early return） | 修饰键直接同步（无伴随输入事件）：C++ 焦点/失焦回调复位卡住的修饰键位后调用（真机证据 2026-12-10：alt+f12 开面板吞掉 alt 抬起，ALT 位卡整场会话 86 分钟，ctrl+c/ctrl+d/退格全被污染成 ESC 前缀序列，P2 终端批）。注入后经 `sync_modifiers` 产 `ModifiersChanged(空)`，应用侧 `pointer.modifiers` 立即清零 | P2 终端批（stuck-modifier 修复） |
| 18 | src/platform/ohos.rs | re-export 表 | 追加 `inject_modifiers` | winc-ohos 胶水层经 `winit::platform::ohos` 消费注入（`winc_ohos_modifiers_reset()` → `winit_ohos::inject_modifiers(0)`） | P2 终端批（stuck-modifier 修复） |
| 19 | src/platform_impl/ohos/mod.rs | `InjectedEvent` 新变体 `DragHover{x,y}`/`DragLeave`/`DragDrop{x,y,paths:Vec<PathBuf>}`；`inject_drag_hover(x,y)`/`inject_drag_leave()`/`inject_drag_drop(x,y,paths)`（`is_focused` 旁新增）；`dispatch_injected` 三新分支（各自 `callback` 后 early return） | 拖放桥注入（P4-B，ArkTS 通用拖放事件路线）：native Node-API 直连真机实证不可行（registerNodeEvent 对 ArkTS 声明节点返回 106103），事件源改为 ArkTS `onDragEnter/Move/Leave/Drop`（Index.ets 解析 UDMF → napi → C ABI → 此处）。hover 合成 `CursorMoved`（拖拽期间系统停发真实鼠标事件，ohos `drop_point()` 回退 `pointer.mouse` 需持续喂）+ `HoveredFile(PathBuf::new())`（开启 winc-app file_drop 的 60Hz 落点跟踪；路径参数 winc-app 不消费）；leave → `HoveredFileCancelled`；drop 先合成 `CursorMoved`（`drop_file()` 落点精确）再逐 path `DroppedFile`（上游多文件多次发语义）。hover/drop 的 CursorMoved 均不做修饰键同步（ArkTS DragEvent 不提供修饰键，避免清掉用户按住的键） | P4-B 拖放批 |
| 20 | src/platform/ohos.rs | re-export 表 | 追加 `inject_drag_hover`/`inject_drag_leave`/`inject_drag_drop`；doc 段补 P4-B 拖放桥说明 | winc-ohos 胶水层经 `winit::platform::ohos` 消费注入（`winc_ohos_drag_hover/leave/drop()`） | P4-B 拖放批 |

### 未改动（有意保留）

- `Cargo.toml`：ohos 后端仅用 std + smol_str（已在依赖中），无需新增依赖（登记表第 1 行的"如需要"未发生）。
- `src/`（公共 API 语义）、`docs/`、`examples/`、`tests/` 上游原样；`.cargo-ok`/`.cargo_vcs_info.json`/`Cargo.toml.orig` 为 registry 解包副产物。
- dev-dependencies / 其他平台后端零改动：host（windows/macos/linux）构建走原 cfg 分支不受影响。

## 验证

- `cargo check --target aarch64-unknown-linux-ohos --no-default-features --features rwh_06`：零错误（仅 cfg_aliases 宏上游自带 warning）。
- 顶层 winc 工作区 `cargo build --target aarch64-unknown-linux-ohos --release`：随 winc-app 全闭包编译通过（T007）。
- 宿主（Windows）`cargo test --lib`（测试批次 2026-12-10）：23 通过 / 0 失败（keycodes 9 + ohos 后端 9 + 上游 event/error 5）；仅剩 cfg_aliases build-script 上游 warning。
- 宿主 `cargo check`（非 test cfg）与 `scripts/tests/cargo-check-forks.ps1` 四项全 PASS：测试门控不影响正常构建。
