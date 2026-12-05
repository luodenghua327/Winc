---
name: Winc 鸿蒙 PC 移植 — P0 Spike + 接入真实渲染
overview: 在 HUAWEI MateBook Pro S（aarch64 鸿蒙 PC，API 26）上完成 Winc 移植的 P0 验证阶段：安装 Rust 工具链（本机原生构建，非交叉编译）、Rust cdylib 编入 HAP、XComponent + OHNativeWindow 渲染出图、事件注入、文件授权实测、进程限制实测，并尝试让 Winc 的真实渲染引擎（fork 后的 cpui-render 离屏路径 + swash 字体）在 XComponent 上渲染文本/语法高亮内容。
todos:
  - M0 前置检查（磁盘/Developer 模式/devecocli/hdc），备份将被修改的文件
  - M1 手动安装 Rust 工具链（host/target = aarch64-unknown-linux-ohos），hello world 真机运行验证
  - M2 创建 winc-ohos Rust cdylib crate（纯 C ABI），CMake 集成 cargo 构建，.so 编入 HAP
  - M3 C++ NAPI 桥接层扩展：XComponent 注册、OHNativeWindow 出图、渲染线程、事件回调转发 Rust
  - M4 ArkTS Index.ets：XComponent(SURFACE) + 测试面板（渲染/事件日志/文件选择）
  - M5 文件授权实测：DocumentViewPicker 文件夹 + persistPermission → Rust std::fs 读写/遍历/mmap
  - M6 fork cpui-render 0.1.2（cargo vendor + cfg 裁剪 winit/softbuffer），离屏渲染真实文本到 XComponent
  - M7 拉伸目标：winc-core + winc-syntax 渲染语法高亮代码内容
  - M8 P0 收尾：进程限制实测（随包 ELF exec）、性能测量、撰写 P0 结论文档
---

# Winc → HarmonyOS 7 PC 移植：P0 Spike 计划

## Goal

在鸿蒙 PC 上完成 Winc（Rust 自绘桌面编辑器，GPL-3.0）移植的第一阶段验证（对应 [评估报告](docs/Winc-鸿蒙移植可行性评估报告.md) 第 8/11 节）：

1. Rust 工具链在本机（aarch64 鸿蒙 PC）可用，可原生构建 `aarch64-unknown-linux-ohos`。
2. Rust cdylib 编入 HAP，ArkTS ↔ Rust 桥接打通。
3. XComponent(SURFACE) + OHNativeWindow CPU 渲染出图，帧间隔可测量。
4. 触摸/鼠标/键盘事件注入 Rust（日志验证）。
5. 文件夹授权 + `persistPermission` 后，Rust `std::fs` 读写/遍历/mmap 实测结论。
6. **真实 Winc 渲染**：fork `cpui-render 0.1.2` 裁掉 winit/softbuffer，用其离屏渲染器（`Renderer::offscreen` + swash 字体引擎——即 Winc 真实渲染核心）渲染文本到 XComponent；拉伸目标为用 `winc-core` + `winc-syntax` 渲染语法高亮代码。
7. 形成结论文档：进程限制、文件模型、性能数据、P1 阻塞项清单。

## Scope / Non-goals

**范围内**：上列 M0–M8。所有改动为**新增文件为主**，仅小改现有模板文件（`Index.ets`、`CMakeLists.txt`、`napi_init.cpp`→拆分、`oh-package.json5`）。

**范围外（本轮不做）**：
- winit OHOS 后端 / fork（P1，见报告 §6.1）
- 完整 winc-app UI、事件循环移植（P1）
- IME 完整接入（候选窗/预编辑，P2；本轮仅预留桥接位，不做验收）
- Git 内嵌（gitoxide）、远程 SSH、剪贴板、拖放
- `Winc-dev/` 目录内**不做任何修改**（保持上游源码只读，后续 rebase 友好）

## Current State And Constraints

### 环境事实（已验证）

| 项 | 状态 |
|---|---|
| 本机 | HUAWEI MateBook Pro S，aarch64，HarmonyOS 7（API 26），2in1；hdc 串号 `127.0.0.1:40497`（执行时用 `devecocli device list` 重新确认） |
| 工程 | `MyApplication1`，`build-profile.json5` 已配 targetSdk/compatibleSdk `26.0.0`，deviceTypes 含 `2in1`；entry 模块为默认 NAPI 模板（`napi_init.cpp` + CMake + `types/libentry`） |
| 源码 | `Winc-dev/` 已克隆（VERSION 0.2.441，18 crates，edition 2024，MSRV 1.89，rust-toolchain 钉 1.99.1） |
| Rust | **本机未安装**；无 rustup（rustup 无 ohos host 的 rustup-init，404 已验证） |
| 网络 | `static.rust-lang.org` 可达且 dist 频道含 `aarch64-unknown-linux-ohos` 的 rustc/cargo/rust-std（host tools，Tier 2）；`static.crates.io` 可达；`index.crates.io` sparse 可达 |
| SDK | `/data/service/hnp/hmos-clt.org/hmos-clt_1.0.0/sdk/default/openharmony/`：`llvm/`（OHOS LLVM 工具链）、`native/`（NDK sysroot：`libace_napi.z.so`、`libnative_window.so`、`libace_ndk.z.so` 等）；`toolchains/hdc` |
| 工具 | `devecocli` 可用；项目**不是 git 仓库**（回滚需手动备份） |

### 架构研究结论（已由源码探索确认）

- Winc 帧生产：`winc-app` → `cpui_render::Renderer::draw(|frame| view::draw(app, frame))`；呈现（softbuffer/IOSurface）在**外部 crate cpui-render 内部**。
- **离屏路径已存在**：`Renderer::offscreen(w,h,scale,bg)` + `draw()` + `snapshot() -> Snapshot{ pixels: Vec<u32> /*0x00RRGGBB*/, width, height }`，零窗口依赖（`Winc-dev/crates/winc-app/src/app/snapshot/mod.rs:140,267,616-667`）。
- **唯一硬阻碍**：cpui-render 0.1.2 无条件依赖 winit/softbuffer/objc2/fontconfig（Cargo.lock:534-556），ohos 上无法编译 → 需 fork + cfg 裁剪（见 M6）。
- `winc-core`/`winc-syntax`/`winc-editor`/`winc-config`/`winc-i18n` 均**无 winit 依赖**，可作为 path 依赖被外部 workspace 引用（workspace 继承可跨 workspace 解析）。
- 字体：`FontSet.mono/ui` 支持 `FontSpec::Path`（直读 .ttf，swash+memmap2），可指向系统字体或 HAP 内置字体，无需 fontconfig。
- 快照像素格式 `0x00RRGGBB`（XRGB8888）与 `OHNativeWindow` 的 `NATIVEBUFFER_PIXEL_FMT_RGBX_8888` 直接对应，逐行 memcpy 即可上屏。

### ArkTS / 工程约束

- ArkTS 严格模式：无 `any`/`as`/结构类型；NAPI 导出需在 `types/libentry/Index.d.ts` 声明接口。
- 本轮仅小改 ArkTS；遵循现有模板风格。
- 权限：Picker + `persistPermission` 不需要 `module.json5` 新权限声明；无新 `ohos.permission.*`。
- 资源：测试面板文案硬编码即可（Spike 性质，不做多语言资源）；如 linter 要求再补 `$string`。

## Design

### 总体架构（本轮落地形态）

```
ArkTS  Index.ets
 ├─ XComponent(type: SURFACE, libraryname: "entry")   ← 原生注册入口
 ├─ 测试面板：渲染开关 / 事件日志 / 文件选择(DocumentViewPicker) / persistPermission
 └─ import nativeVip from 'libentry.so'               ← d.ts 声明在 types/libentry
C++    libentry.so（现有 NAPI 模板扩展，薄桥接层）
 ├─ NAPI 导出：startRender/stopRender/runFsTest/getVersion 等
 ├─ OH_NativeXComponent 注册：surface 生命周期、touch 回调
 ├─ 渲染线程：请求 OHNativeWindow buffer → 向 Rust 要像素 → memcpy → flush；统计帧间隔
 └─ 事件转发：touch（native 回调）+ mouse/key（ArkTS 侧 NAPI 调用）→ extern "C" 进 Rust
Rust   libwinc_ohos.so（新建 cdylib crate，纯 C ABI，不依赖 NAPI）
 ├─ winc_ohos_version() / winc_ohos_render_rgba(w,h,buf) 填充像素（M3 先纯色/渐变）
 ├─ 事件处理入口（M3 先日志）
 ├─ 文件实测 winc_ohos_fs_probe(path,...)（M5）
 ├─ cpui-render fork（M6）：离屏 Renderer + FontSystem(Path 字体) → 像素
 └─ 拉伸（M7）：winc-core Rope + winc-syntax DFA 高亮 → frame.text 绘制
构建   entry/src/main/cpp/CMakeLists.txt
 └─ add_custom_command: cargo build --release (target aarch64-unknown-linux-ohos, host==target 原生构建)
     → libwinc_ohos.so 作为 IMPORTED 库链接进 libentry.so，随 HAP 打包
```

### 关键设计决策

1. **C++ 薄桥 + Rust 纯 C ABI**（而非 Rust 直接做 NAPI/napi-rs）：现有 C++ NAPI 模板已验证可用；Rust 侧不碰 NAPI 头文件，边界是 `extern "C"`，风险最低、可增量验证。napi-rs 虽支持 ohos，但引入额外依赖链风险，本轮不采用。
2. **本机原生构建**：host == target == `aarch64-unknown-linux-ohos`，无需交叉编译。工具链从 `static.rust-lang.org/dist` 手动安装（dist tarball 解压到 `$HOME` 下），无 rustup。
3. **渲染职责切分**：窗口/缓冲/上屏归 C++（OHOS NDK 标准 API），像素生产归 Rust（后续可整体移入 Rust，P1 再说）。
4. **cpui-render 采用 fork-vendor 策略**（M6）：`cargo vendor` 拉源码 → 检查其 Cargo.toml 平台门控 → 将 winit/softbuffer/objc2/fontconfig/windows-sys 依赖移入非 ohos 的 target cfg（保留 `Renderer::offscreen*`、`FontSystem`、`Frame`、swash 合成路径）→ `[patch.crates-io]` 指向本地 fork。**兜底**：若内部代码耦合超出预期（如模块顶层 `use winit`），降级为直接用 swash + memmap2 手写最小文本渲染 harness（仍验证"真实 Winc 字体引擎"路径）。
5. **字体方案**：优先 `FontSpec::Path` 指向系统字体（探测 `/system/fonts/` 可读的 .ttf/.ttc，如 HarmonyOS Sans / 等宽字体）；不可读则把一个系统字体文件复制进 HAP `rawfile` 加载。CJK 字体必须验证（中文渲染是验收项）。
6. **事件注入双通道**：touch 走 `OH_NativeXComponent` 原生回调（C++ 直接获得）；mouse/key 走 ArkTS XComponent 的 `onMouse`/包裹层键盘事件 → NAPI → C++ → Rust。P0 只验证"事件到达 Rust 并正确分类"，不做完整交互。
7. **`Winc-dev/` 保持只读**：M7 通过 path 依赖引用其 crates（跨 workspace 继承可解析），不改动上游任何文件。

## Key Files

**新建：**

| 文件 | 用途 |
|---|---|
| `entry/src/main/cpp/winc-ohos/Cargo.toml` | Rust cdylib crate `winc_ohus`（最终产物 `libwinc_ohos.so`） |
| `entry/src/main/cpp/winc-ohus/src/lib.rs` | C ABI 导出（version/render/events/fs_probe） |
| `entry/src/main/cpp/winc-ohus/.cargo/config.toml` | 链接器配置（NDK lld + sysroot） |
| `entry/src/main/cpp/winc-ohus/vendor/`（M6） | cpui-render fork + vendor 依赖 |
| `entry/src/main/cpp/xcomp.h` / `xcomp.cpp` | XComponent 注册、native window 管理、渲染线程、事件转发 |
| `entry/src/main/cpp/render_bridge.h` | C++↔Rust C ABI 声明（与 Rust 侧 `#[no_mangle] extern "C"` 一一对应） |
| `docs/P0-结论.md`（M8） | 实测结论与 P1 输入 |
| `docs/.backup-p0/`（M0） | 被修改模板文件的备份 |

**修改（先备份）：**

| 文件 | 改动 |
|---|---|
| [entry/src/main/cpp/CMakeLists.txt](entry/src/main/cpp/CMakeLists.txt) | cargo 构建自定义命令、链接 `libwinc_ohos.so`、设置 `CMAKE_LIBRARY_OUTPUT_DIRECTORY` 保证随 HAP 打包 |
| [entry/src/main/cpp/napi_init.cpp](entry/src/main/cpp/napi_init.cpp) | NAPI 导出扩展（薄封装，调 `render_bridge`） |
| [entry/src/main/cpp/types/libentry/Index.d.ts](entry/src/main/cpp/types/libentry/Index.d.ts) | 新增导出的 TS 声明 |
| [entry/src/main/ets/pages/Index.ets](entry/src/main/ets/pages/Index.ets) | XComponent + 测试面板 |
| [entry/oh-package.json5](entry/oh-package.json5) | 不需改（libentry 依赖已存在） |

**只读引用：**

- `Winc-dev/crates/winc-core`、`Winc-dev/crates/winc-syntax`（M7 path 依赖）
- 离屏渲染参考实现：`Winc-dev/crates/winc-app/src/app/snapshot/mod.rs`
- 字体集参考：`Winc-dev/crates/winc-app/src/app/lifecycle/appearance.rs:246-306`

## Execution Sequence

> 每个里程碑独立可验收；若 M6 受阻，M0–M5 + M8 的成果依然完整成立。

### M0 前置检查与备份（0.5h）

1. `df -h $HOME` 与项目盘（工具链 ~1.5GB、cargo 缓存 ~1GB、target ~1GB）；空间不足则清理或改用外置路径。
2. `devecocli device list` 确认本机串号；Developer 模式已开（已验证 hdc 可用）。
3. 备份将被修改的 4 个文件到 `docs/.backup-p0/`（项目非 git 仓库，这是唯一回滚手段）。
4. 记录 `$HOME` 可写性与绝对路径（后续工具链安装位置）。

### M1 Rust 工具链安装（原生构建，0.5-1 天）

1. 下载（`curl -O`，host triple `aarch64-unknown-linux-ohos`）：
   - 优先 `https://static.rust-lang.org/dist/channel-rust-1.99.1.toml` 对应组件；404 则用 `channel-rust-stable.toml`（须 ≥1.89 满足 edition 2024）。
   - 组件：`rustc-*`、`cargo-*`、`rust-std-*`（均需 aarch64-unknown-linux-ohos 版本；channel toml 里 219 处引用已确认存在）。
2. 解压安装到 `$HOME/.rust-portable/`（`install.sh --prefix=` 或直接 tar 解压拼 PATH）。
3. 验证：`rustc --version`、`rustc --print target-list | grep ohos`、`cargo new hello && cargo run`（本机直接运行产物——同时验证了"设备上可执行 ELF"）。
4. 写 `winc-ohus/.cargo/config.toml`：目标 `aarch64-unknown-linux-ohos` 链接器用 SDK 的 `openharmony/llvm/bin/lld`（或 clang），必要时 `link-arg=--sysroot=<openharmony/native/sysroot>`；跑通一个链接 `libace_napi.z.so` 之外无依赖的 cdylib hello。
5. 常见坑预案：musl/libc ABI 差异（报告 §5 提到的 `timespec` 字段类型）、lld 找不到 `c++`/`unwind` → 补 sysroot 库路径。

### M2 Rust cdylib + CMake 集成（0.5-1 天）

1. 创建 crate（`crate-type = ["cdylib"]`，`name = "winc_ohus"` → `libwinc_ohos.so`）。
2. `lib.rs` 导出 C ABI：`winc_ohus_version() -> *const c_char`、`winc_ohus_render_rgba(w:u32,h:u32,buf:*mut u32)`（M2 阶段填纯色/渐变）。
3. `CMakeLists.txt`：`add_custom_command` 调 `cmake -E env PATH=<rust>/bin:$ENV{PATH} cargo build --release --manifest-path .../Cargo.toml`，OUTPUT 指向 `target/aarch64-unknown-linux-ohos/release/libwinc_ohos.so`；`IMPORTED` 库链接给 `entry`；`set(CMAKE_LIBRARY_OUTPUT_DIRECTORY ${NATIVERENDER_ROOT_PATH}/../../../libs/${OHOS_ARCH})` 确保 hvigor 打包两个 .so。
4. 验收：`devecocli build` 成功，HAP 解包确认含 `libentry.so` + `libwinc_ohos.so`。

### M3 XComponent 出图 + 事件注入（1-2 天）

1. `xcomp.cpp`：`OH_NativeXComponent` 注册（`napi_get_named_property` 拿 `OH_NativeXComponent*`、`RegisterCallback`：`OnSurfaceChanged/OnSurfaceCreated/OnSurfaceDestroyed/DispatchTouchEvent`）。
2. Surface 创建后取 `OHNativeWindow*`：`NativeWindowRequestBuffer` + `NativeWindow::NativeWindowMapBuffer` 写 `RGBX_8888` 帧 → `NativeWindowFlushBuffer`。
3. 渲染线程：`std::thread` + 条件变量，按 vsync 尽力循环；每帧先调 Rust `winc_ohus_render_rgba` 拿像素再 memcpy 上屏；`steady_clock` 统计帧间隔并每秒 hilog 一次。
4. 事件：touch 从 native 回调直接进 Rust 日志函数；mouse/key 由 ArkTS `onMouse`/外层 `onKeyEvent` → NAPI `injectEvent(type,x,y,code,...)` → Rust 日志（`hilog` 或 stderr 重定向可见即可）。
5. NAPI 导出：`startRender` / `stopRender` / `getVersion` / `injectEvent`；同步更新 `Index.d.ts`。
6. 验收：真机运行，XComponent 区域显示 Rust 产生的动态渐变；触摸/鼠标/键盘操作在日志中看到正确事件序列；帧间隔数据落日志。

### M4 ArkTS 测试面板（0.5 天）

`Index.ets` 重写为：XComponent(SURFACE, `libraryname: "entry"`) 占主体；右侧/底部测试栏：
- 「开始/停止渲染」按钮（调 `startRender/stopRender`）
- 版本显示（`getVersion`，验证 NAPI↔Rust↔C++ 全链路）
- 「选择文件夹」（M5）、「FS 实测」按钮 + 结果文本区
- 事件日志滚动区（`onMouse`/键盘注入示例）
- XComponent 上 `onMouse` 转发

### M5 文件授权实测（0.5-1 天）

1. ArkTS：`DocumentViewPicker.selectFolder()` → `persistPermission([uri])`；取授权后的真实路径（PC 形态下 `file://` URI 与沙箱外真实路径的映射，通过 `fileIo`/`fs` API 或 URI 解析获得），经 NAPI 传给 C++ → Rust。
2. Rust `winc_ohus_fs_probe(path, out_report)`：依次实测并返回结构化结果——
   - `std::fs::read` / `write`（新建、修改、删除）
   - 目录递归遍历（`read_dir`，计深/计数）
   - `mmap`（memmap2 打开 >10MB 文件）
   - 追加：`libc::inotify_init/watch` 变化监听（可选，失败记录原因）
3. 结果展示在测试面板；同步写入 `docs/P0-结论.md`（报告 R3 风险的实测答案）。
4. 验收：授权目录内读写/遍历/mmap 全通过；记录任何失败与 errno。

### M6 fork cpui-render → 真实 Winc 渲染（2-4 天，本轮核心增值）

1. `cargo vendor`（在 winc-ohus crate 添加 `cpui-render = "0.1.2"` 依赖后执行），得到源码与全部传递依赖。
2. 检查 `vendor/cpui-render/Cargo.toml` 平台门控现状；改造为 fork：
   - 将 `winit`、`softbuffer`、`objc2*`、`fontconfig`/`yeslogic-fontconfig-sys`、`windows-sys`、`web-sys` 等依赖全部限定到 `[target.'cfg(...)'非ohos]`；
   - 源码内窗口化 `Renderer::with_font_system` / winit 类型引用 cfg 掉（保留 `offscreen*`、`FontSystem`、`Frame`、`Snapshot`、swash 路径）；参照 `Winc-dev/.../snapshot/mod.rs` 的调用面保持 API 不动。
   - `[patch.crates-io] cpui-render = { path = "vendor/cpui-render" }`。
3. 字体接入：探测 `/system/fonts/`（`ls` + 读一个小 .ttf 验证可读），选等宽 + CJK 字体作为 `FontSpec::Path`；不可读则从系统复制字体进 `entry/src/main/resources/rawfile/`，运行时拷到沙箱 `cache` 后按 Path 加载。
4. Rust 渲染升级：持有一个 `Mutex<OffscreenRenderer>`（参考 `snapshot/mod.rs:267` `Renderer::offscreen_with(w,h,scale,bg,&font_set)`），`winc_ohus_render_rgba` 改为 `renderer.draw(|frame| frame.text(...中文+英文+样式...))` → `snapshot().pixels` → 复制进 C++ 缓冲。
5. **兜底路径**（fork 受阻时）：crate 直接依赖 `swash + memmap2`，手写最小整形/光栅化/合成（仍属 Winc 真实字体引擎），渲染同样内容。
6. 验收：XComponent 显示 swash 光栅化的中英文混排文本（真实 Winc 渲染管线），截图留证；记录 fork diff 规模（后续上游化参考）。

### M7 拉伸：winc-core + winc-syntax 语法高亮内容（1-2 天，尽力完成）

1. `winc-ohus/Cargo.tom` 加 path 依赖：`Winc-dev/crates/winc-core`、`winc-dev/crates/winc-syntax`（workspace 继承跨 workspace 可解析；若个别 workspace-only 字段报错，在 winc-ohus 侧建同名空 workspace 或将这两个 crate 复制到 `winc-ohus/winc/` 后再依赖——**复制而非修改原目录**）。
2. 用 `ropey` Rope 装载一段内置示例代码（如 Winc 自身 `winc-core` 的一段源码），`winc-syntax` 按语言 DFA 高亮，遍历行 → token 颜色 → `frame.text` 逐行绘制（参考 `Winc-dev/.../view/editor/area/` 的绘制方式，但自写精简版，不引 winc-app）。
3. 验收：XComponent 显示带语法高亮的多行代码 + 行号；验证 winc-core/winc-syntax 在 ohos 上编译运行零问题（P1 的直接输入）。
4. 若 M7 时间不足：仅验证两个 crate 能编译进 `libwinc_ohos.so`（`cargo build` 通过）即记为部分达成。

### M8 P0 收尾（0.5 天）

1. **进程限制实测**（报告 §6.2 待验证项）：rustc 产出一个静态链接的 hello ELF，放 `rawfile` 随包；运行时拷到 `cache` 目录 `std::process::Command` 尝试执行，记录 errno/SELinux 拒绝信息 → 结论写入文档（预期：失败；此结论决定 P2 工具链策略）。
2. **性能测量**（报告 §10.2）：冷启动到首帧（Ability 启动→首帧 hilog 时间戳）、滚动帧时间（改 buffer 内容制造滚动）、按键→帧更新（面板按钮触发计时）。数据与建议门槛对比写入文档。
3. 撰写 `docs/P0-结论.md`：文件模型结论、进程限制结论、性能数据、cpui-render fork 状态与 diff、P1 阻塞项与建议（winit OHOS 后端方案确认）。
4. 汇总 GPL 合规提示：本轮产物若分发需附源码（报告 §12）。

## Verification

按里程碑递进验证，全部使用 `devecocli`：

```sh
# 构建（每里程碑至少一次）
devecocli build

# 真机部署运行（本机即目标设备；串号以 device list 实时为准）
devecocli device list
devecocli run --device 127.0.0.1:40497

# UI 验证与截图留证（docs/shots/）
devecocli ui screenshot --device 127.0.0.1:40497 --path docs/shots/

# 事件/性能/崩溃日志
devecocli log --bundle-name com.example.myapplication --from 5m --tail 300
devecocli log --crash --bundle-name com.example.myapplication

# ArkTS 静态检查（改动了 Index.ets / d.ts 后）
devecocli check lint
```

验收标准（对照报告 §10.2 P0 指标）：
- M2：HAP 内含两个 .so；`getVersion()` 返回 Rust 版本串。
- M3：动态渐变上屏；触摸/鼠标/键盘事件日志完整；帧间隔 ≤ 16.6ms 量级（60fps 预算内或记录差距）。
- M5：授权目录 fs 探测全绿，报告写明结论。
- M6：swash 渲染中英文可见（截图比对）；fork 后 `cargo build` 无 winit/softbuffer 链接残留。
- M7（尽力）：语法高亮代码帧上屏。
- M8：`docs/P0-结论.md` 完整覆盖四个待验证项。

## Risks And Compatibility

| 风险 | 缓解 |
|---|---|
| Rust dist 无 1.99.1 host 组件（channel 404） | 降级最新 stable（≥1.89 即满足 edition 2024；仅本轮自建 crate 受影响，`Winc-dev` 本身不构建） |
| lld/sysroot 链接失败（unwind、c++ 库路径） | 用 `openharmony/native/sysroot` 补 `-L`；rustc 默认 `rust-lld` + `-C link-self-contained`；参照社区 ohos 交叉编译记录 |
| cpui-render 内部 winit 耦合超预期（模块顶层 use、类型泄漏进公共 API） | 兜底：swash 手写 harness（M6 第 5 步）；fork 状态如实写入结论文档，P1 再攻坚 |
| `/system/fonts` 沙箱不可读 | 复制系统字体进 rawfile（包体 +几 MB，可接受） |
| hvigor 未打包 libwinc_ohos.so | `CMAKE_LIBRARY_OUTPUT_DIRECTORY` 指向 `entry/libs/arm64-v8a`；构建后解包 HAP 核对 |
| mouse/key 事件 ArkTS 侧拿不全（XComponent 键盘焦点） | P0 只需日志验证；拿不到的通道记入结论，P1 由 winit 后端解决 |
| cargo 网络拉取受限（index 403 之类） | 已验证 static.crates.io/index 可达；必要时 `cargo vendor` 离线化 |
| 本机磁盘/内存不足以跑 cargo 构建 | M0 检查；不足则只 build 关键 crate（不拉全部 Winc 依赖树），M7 降级为"仅编译验证" |
| GPL 合规 | 本轮为内部验证不分发；结论文档记录分发前提（附源码） |

## Rollback

1. 项目非 git 仓库 → M0 已把 4 个被修改文件备份到 `docs/.backup-p0/`；回滚 = 用备份覆盖回去 + 删除新建目录（`entry/src/main/cpp/winc-ohus/`、`xcomp.*`、`render_bridge.h`、`docs/shots/`、`docs/P0-结论.md`）。
2. Rust 工具链（`$HOME/.rust-portable/`）与 cargo 缓存独立于工程，`rm -rf` 即彻底清除，不影响工程与系统。
3. `Winc-dev/` 全程只读，无需回滚。
4. 构建缓存：`devecocli build clean` 可复位 hvigor 产物。
