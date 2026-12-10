# cpui-render fork 补丁清单（P0 + P1）

上游：cpui-render 0.1.2（https://github.com/DEEIX-AI/cpui，Apache-2.0）。
P0 OHOS 裁剪见 `Cargo.toml` 头注释（winit/softbuffer/fontconfig ohos 门控、`/system/fonts` 扫描）。

## P1（Winc 鸿蒙 PC 移植）

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| Cargo.toml | 新增 `[target.'cfg(target_env = "ohos")'.dependencies] winit = { path = "../winit", default-features = false, features = ["rwh_06"] }` | P1 D3：ohos 需要接收 winit 窗口（离屏内部渲染 + 回调上屏）；x11/wayland/wayland-dlopen 等桌面特性不需要 |
| src/renderer.rs | `use winit::window::Window` 改为无条件（去掉 not-ohos 门控） | ohos 路径需要窗口类型 |
| src/renderer.rs | `Renderer` 增加 ohos 专属字段 `window: Option<Arc<Window>>`（`with_target` 初始化为 `None`） | 窗口渲染器持有 winit 窗口：resize() 重读 inner_size/scale_factor |
| src/renderer.rs | 新增 ohos 版 `Renderer::with_font_system(window, background, fonts)`：按 `window.inner_size()`×`scale_factor()` 建离屏 `Target::Image`，记录窗口 | winc-app events.rs:186 无条件调用该构造器（D3 决策：ohos 保持离屏渲染，呈现走 C ABI） |
| src/renderer.rs | ohos 版 `resize()` 由空操作改为重读窗口尺寸/缩放，尺寸变化时重建离屏图像并置 `stale` | 窗口化↔全屏切换（US1 SC7）需要重建帧缓冲 |
| src/renderer.rs | 新增 `PRESENT_HOOK: Mutex<Option<extern "C" fn(*const u32, u32, u32) -> i32>>` 静态与 `set_present_hook()`；`draw()` 画完 `Target::Image` 后，窗口渲染器经该回调把整帧像素交 C++（xcomp.cpp `winc_ohos_present_frame`：RequestBuffer→memcpy→FlushBuffer） | Rust→C++ 呈现（plan.md C ABI present 组）；用注册回调而非 extern 符号：libentry.so 是 dlopen 加载方，libwinc_ohos.so 的未定义符号不会对它解析；`Mutex<Option<fn>>` 存函数指针无需 unsafe（crate 级 `unsafe_code = "deny"`） |
| src/renderer.rs | `draw()` 返回值：回调未注册（离屏/基线构建）→ 保持原 `true`；注册且回调返回非 0（无空闲缓冲等）→ 返回 `false`，winc-app 按帧跳过重试 | 与桌面 `Presenter::frame` 的「无缓冲→本帧未画成」语义对齐（lifecycle.rs draw_scrolled→retry_frame） |
| src/lib.rs | `#[cfg(target_env = "ohos")] pub use renderer::set_present_hook;` | winc-ohos 胶水层（C ABI 注册入口）调用 |
| Cargo.toml | 桌面组 `[target.'cfg(not(target_env = "ohos"))'.dependencies]` 的 winit 由 registry `version = "0.30"` 改为 `path = "../winit"`（指向本 fork；默认特性） | cargo 单源规则：registry 源与 path 源不能同名共存（"different source paths depending on the build target"）；两目标组同指 fork，ohos 组保持 `default-features = false, features = ["rwh_06"]` |
| src/renderer.rs | `with_buffers()`：`if let Target::Image` 改为 `match` + `#[cfg(not(target_env = "ohos"))] Target::Window(..) => {}` 空 臂 + `Target::Image` 臂（原 if-let 体原样移入） | T033 清理：ohos 上 `Target` 单变体，`if let` 触发 `irrefutable_let_patterns` 警告；match 空臂保住桌面两变体穷尽性，两平台行为不变 |
| src/renderer.rs | ohos 版 `resize()` 内 `let Target::Image(..) else { return; }` 改为普通不可反驳 `let Target::Image(images) = &mut self.target;` | T033 清理：ohos 上 else 臂不可达（`unreachable_else` 警告）；该函数本就 `#[cfg(target_env = "ohos")]`，无桌面影响 |
| src/renderer.rs | `present_drawn()`（ohos 专属）内同样去 `else { return drawn; }`，改普通 `let` | 同上（`unreachable_else` 警告清理） |
| src/text.rs | `fontconfig` 模块门控改双臂：真 fontconfig 限 `all(target_os = "linux", not(target_env = "ohos"))`，空桩臂 `any(not(target_os = "linux"), target_env = "ohos")`；桩内 `for_char`/`files` 的 `allow(dead_code)` cfg_attr 追加 `target_env = "ohos"` | ohos 无 libfontconfig，字体来自 `/system/fonts`（font_path.rs 扫描）；原 P0 清单「等 14 处门控」未尽列出，此处补登记（审计 patches-audit.ps1 要求逐文件可追溯） |

## P0（Spike 阶段，既有）

- `Cargo.toml` 头注释所列门控（winit/softbuffer/fontconfig/yeslogic）。
- `src/text/font_path.rs`：ohos 扫描 `/system/fonts`。
- `src/present.rs`、`src/renderer.rs` 等 14 处 `target_env = "ohos"` 门控（Target::Window 移除等）。
