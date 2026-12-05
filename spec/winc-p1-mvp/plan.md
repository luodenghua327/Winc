# Implementation Plan: Winc 鸿蒙 PC 移植 P1 MVP

**Input**: Feature specification from `spec/winc-p1-mvp/spec.md`

## Summary

以 **fork winit 0.30.13 加 OHOS 平台后端**为事件层骨架，把真实 winc-app 编辑器 UI 移植到鸿蒙 7 PC（替换 P0 Spike 面板），完成"打开工程文件夹 → 浏览目录树 → 打开/编辑/保存"的日常可用编辑闭环，并覆盖语法高亮、基础中文输入（IME）、文件内/工程内搜索、Markdown/图片预览。呈现层复用 P0 已验证的 offscreen cpui-render + OHNativeWindow 通路；文件层复用 P0 已验证的 Picker 授权 → persistPermission → Rust fs/mmap/inotify 通路；全部 fork（winit、cpui-render、vendored Winc 工作区）维护为可 rebase 的 cfg 门控补丁集。

## Technical Context

**Language/Version**: Rust 1.99.1（edition 2024，与上游一致）/ C++（NDK）/ ArkTS（API 26 严格模式）
**Primary Dependencies**:

| 组件 | 版本/状态 | 说明 |
|---|---|---|
| winit | 0.30.13（Cargo.lock 锁定） | fork 加 OHOS 后端，参照 tao 已合并实现 |
| cpui-render | 0.1.2 fork（工程内 `entry/src/main/cpp/cpui-render/`，P0 M6 已裁剪） | OHOS 上保持 offscreen-only + 新增窗口呈现接线 |
| winc 工作区 | 上游 `Winc-dev/` VERSION 0.2.441（只读） | P1 在工程内 vendor 必需 crate 闭包为 fork |
| notify | 8（上游 workspace） | inotify 后端（Linux 路径），P0 已验证原始 inotify |
| pulldown-cmark / png / zune-jpeg / gif / image-webp | 0.13 / 0.18 / 0.5 / 0.14 / 0.2 | Markdown 与图片预览，纯 Rust |
| winc-search / winc-preview / winc-editor / winc-core / winc-syntax | 上游 crate | 探查确认纯 Rust、低平台耦合，详见 Research & Decisions |

**State Management**: UI 状态全部在 Rust 侧（winc-app 自绘，无 ArkUI 状态管理参与）；ArkTS 壳仅路由原生事件与系统弹窗（沿用现状，V1 装饰器模板）
**Storage**: 应用沙箱目录（Rust 侧走 winc-config 既有持久化；ArkTS 侧授权 URI/最近工作区走 dataPreferences）
**Testing**: 真机人工 + uinput 注入 + a11y 树取证 + hilog（P0 沉淀的验证方法论）；Rust 侧沿用上游 cargo test（主机可跑部分）
**Target Platform**: HUAWEI MateBook Pro S（aarch64，HarmonyOS 7 / API 26，2in1），USB 直连部署
**Project Type**: 桌面应用移植（ArkTS 薄壳 + Rust cdylib + C++ NAPI 桥）
**Performance Goals**: 稳态 ≥45fps（P0 实测 47–55）；冷启动到首帧 ≤1s（P0 实测 ~197ms）；按键→帧更新单帧内；工程搜索 3s 内
**Constraints**: 应用沙箱无 exec/子进程（P0 M8 定论）；`Winc-dev/` 上游只读；GPL 产物仅内部验证不分发
**Scale/Scope**: 上游 18 crates / ~47.8 万行；P1 依赖闭包为其中子集 + winit/cpui-render 两个 fork

### Execution Sequence (Milestones)

| 里程碑 | 内容 | 验收要点 |
|---|---|---|
| M0 编译基线 | vendor winc-app 依赖闭包、cfg 手术清单落地、winc-app（裁剪后）`cargo build --target aarch64-unknown-linux-ohos` 通过、notify/winc-search/winc-preview 编译验证 | 交叉编译零错误；补丁清单成文 |
| M1 winit OHOS 后端 | fork winit 0.30.13、EventLoop/Window/proxy、事件注入 C ABI、专用线程 run_app 通路 | 探针页验证事件全链路（键鼠/touch/生命周期）到达 `ApplicationHandler` |
| M2 窗口呈现 | cpui-render fork `with_font_system` OHOS 接线、draw→snapshot→present 链、resize/surfaceDirty 复用 | 探针渲染帧率 ≥45fps；全屏切换无回归 |
| M3 真实 UI 上屏 | winc-app 主 run 路径上机、ArkTS 壳精简、基础键鼠交互、性能基线 | 真实 Winc 界面真机可交互；冷启动 ≤1s |
| M4 文件子系统 | `App::pick` OHOS 分支、目录树、打开/编辑/保存、watcher 接入、外部变更提示 | US2/US3 验收场景全过；重启恢复工作区 |
| M5 语法高亮回归 | 真实编辑器视图高亮验证（DFA/跨行/配色） | US4 验收场景过 |
| M6 基础 IME | SDK spike → 隐藏 TextInput 桥 → Ime 事件全链 → 候选定位 | US5 验收场景过（中文闭环） |
| M7 搜索 | 文件内 + 工程内搜索真机验证 | US6 验收场景过（500 文件 3s 内） |
| M8 预览 | Markdown 渲染 + 图片预览（PDF 明确不支持提示） | US7 验收场景过 |
| M9 P1 收尾 | 回归（全屏切换 5 次/性能/冷启动）、补丁集整理（三个 fork rebase-ready）、P1 结论文档 | SC-001~007 全核对；`docs/P1-结论.md` |

依赖关系：M0 → M1 → M2 → M3 严格串行（阻塞链）；M4 依赖 M3；M5/M6/M7/M8 依赖 M4（需文件流）可并行推进；M9 收尾全依赖。

## Project Structure

### Documentation (this feature)

```text
spec/winc-p1-mvp/
├── spec.md              # 需求规范（已定稿）
├── plan.md              # 本文件
└── tasks.md             # Phase 3 生成
```

### Source Code (repository root)

```text
entry/src/main/
├── cpp/
│   ├── CMakeLists.txt            # 扩展：winit fork / vendored winc crates 构建
│   ├── napi_init.cpp             # NAPI 导出扩展（生命周期/键盘/pick/IME）
│   ├── xcomp.h / xcomp.cpp       # P0 已验证：XComponent 回调、buffer 管理、事件转发（保留并扩展）
│   ├── render_bridge.h           # C ABI 声明扩展（key/IME/pick/生命周期组）
│   ├── winc-ohos/                # P0 已有 cdylib：OHOS 平台胶水 + app 启动入口
│   ├── winit/                    # 新增：winit 0.30.13 fork（platform_impl/ohos 后端）
│   ├── cpui-render/              # P0 已有 fork：扩展 OHOS 窗口呈现接线
│   ├── winc-core/ winc-emoji/ winc-syntax/   # P0 已 vendor（零裁剪）
│   └── winc/                     # 新增：vendored Winc 工作区闭包（winc-app 等，cfg 门控 fork）
├── ets/pages/Index.ets           # 精简为薄壳：全屏 XComponent + 隐藏 TextInput(IME) + Picker 编排
└── resources/                    # 权限声明等沿用
docs/                             # P1 进度/结论文档（沿 P0 惯例）
```

**Structure Decision**: 沿用工程既有架构（P0 建立的 entry NAPI 模板 + cpp/ 内 fork/vendor 布局 + ArkTS 单页壳）。不引入 MVVM：UI 为 Rust 自绘，ArkTS 侧无业务状态，Index.ets 保持单文件薄壳。新增目录仅三个 fork/vendor（`winit/`、`winc/`、既有 `cpui-render/` 扩展），全部位于 `entry/src/main/cpp/` 既有约定位置；`Winc-dev/` 保持只读。

## Complexity Tracking

无 Constitution 违规需要豁免；结构为现有架构的自然延伸。

## Research & Decisions

### D1: 事件层路线 — fork winit 0.30.13 加 OHOS 后端（已由用户确认）

- **Decision**: fork winit 0.30.13（与 `Winc-dev/Cargo.lock` 一致）至 `entry/src/main/cpp/winit/`，新增 `platform_impl/ohos` 后端，参照 tao 已合并的鸿蒙实现移植事件循环/窗口/输入；winit 公共 API 与上游完全一致。
- **Rationale**: 探查确认 winc-app 与 winit 之间**无抽象层**（`Winc`/`App` 直接实现 `ApplicationHandler`，`app/lifecycle/events.rs` 的大 match 直接消费 winit 事件），绕开 winit 意味着重写整个事件消费面；fork 后端则 winc-app 事件/IME/窗口逻辑（`app/input/keyboard/ime.rs`、`app/lifecycle/events.rs` 等）零改动。
- **Alternatives considered**: Winc 后端抽象层直接实现 OHOS event source（用户已否决）；升级 winit 至更新版本（偏离上游锁定版本，rebase 成本高）。

### D2: 事件循环线程模型 — 专用 Rust 线程 + 跨线程事件注入

- **Decision**: `winc_app::run()` 在专用 Rust 线程执行（由 ArkTS `onWindowStageCreate` 经 NAPI 触发启动）；winit OHOS EventLoop 在该线程泵事件队列；XComponent/NAPI 回调（ArkTS 主线程或系统回调线程）经 C ABI 注入队列并唤醒泵线程。`EventLoopProxy` 的跨线程 user event 是 winit 原生能力，用于 Picked/IME 结果等回投。
- **Rationale**: ArkTS 主线程归 ArkUI 运行时所有，winit 的阻塞式 `run_app` 不能占用；Android 后端同构先例（事件由别的线程喂入）。窗口创建顺序问题（surface 先于/后于 run 启动）用队列缓冲解决：事件注入不丢失，`resumed` 在 surface 就绪后触发。
- **Alternatives considered**: 主线程驱动（不可行，ArkUI 占用）；每事件直调 handler 不排队（handler 非线程安全，且破坏 winit 事件序）。

### D3: 呈现路径 — cpui-render fork 保持 offscreen + C ABI 调 C++ 已验证 buffer 管理

- **Decision**: cpui-render fork 在 OHOS 下保持 offscreen-only 渲染（P0 M6 状态），`Renderer::with_font_system(window)` 在 ohos cfg 下接收 winit OHOS 窗口、内部持有 offscreen 渲染器，`draw()` 产出 snapshot 后经 C ABI 调用 P0 已验证的 `xcomp.cpp` buffer 管理上屏（含 P0 修复轮的 buffer 引用持有 + surfaceDirty 失效逻辑）。
- **Rationale**: P0 的 C++ buffer 管理含全屏切换崩溃修复（`OH_NativeBuffer_Reference` 持引用 + 线程内失效），真机验证充分；移植进 Rust 需完整回归验证，收益仅是少一次 FFI 调用/帧。fork 的 diff 保持最小（renderer.rs cfg 门控 + 新增 ohos 接线），rebase 友好。
- **Alternatives considered**: buffer 管理移植进 Rust（回归风险高，P2 再评估）；继续 P0 的"C++ 渲染循环主动拉 Rust"模式（与 winc-app 的事件驱动 redraw 流程冲突，winc-app 的 dirty→request_redraw→RedrawRequested→renderer.draw 语义必须在 Rust 侧闭环）。

### D4: XComponent/键盘桥 — 保留并扩展 P0 C++ shim

- **Decision**: 保留 `xcomp.cpp`/`napi_init.cpp`（P0 验证），扩展三组能力：① 键盘事件注入（ArkTS 侧键盘回调 → NAPI → C ABI → winit 后端，含 scancode 与修饰键）；② 生命周期注入（窗口创建/销毁/前后台 → winit Resumed/Suspended/Focused/CloseRequested）；③ IME 桥（见 D6）。Rust winit OHOS 后端消费这些注入。
- **Rationale**: XComponent 原生回调注册、OHNativeWindow 获取、NAPI 导出全部已在 P0 打磨；C++ 层职责清晰（原生回调 → C ABI 转发），winit 后端只面向 C ABI，测试面小。
- **Alternatives considered**: Rust 直接 FFI 消费 NDK/XComponent C API（减少一层，但需重写 P0 已验证代码且调试成本高）。

### D5: 文件选择/保存 — `App::pick` 增加 OHOS 分支（上游唯一分派点）

- **Decision**: 在 vendored winc-app 的 `App::pick(kind)`（上游三分支：macOS/Linux portal/Windows rfd）增加 ohos cfg 分支：pick 请求经 NAPI 请求 ArkTS 侧系统 Picker（`DocumentViewPicker`，P0 M5 已验证 API 形态），结果回投 `UserEvent::Picked`/`PickFailed`；下游 `on_picked`/`save_picked` 平台无关零改动。
- **Rationale**: 探查确认 `Pick` 枚举 + `App::pick` 单点分派 + `UserEvent::Picked` 结果路由是上游干净的平台缝；OHOS 分支与 macOS/Linux/Windows 分支同级，手术面最小、风格与上游一致。
- **Alternatives considered**: Rust 侧自绘文件浏览器（P1 不做自绘目录选择 UI，系统 Picker 的授权语义不可替代）；portal/zbus 复用（OHOS 无 D-Bus）。

### D6: IME 桥 — 隐藏 ArkTS TextInput 承载 + 首个任务做 SDK 能力 spike

- **Decision**: 隐藏的 ArkTS TextInput（透明、跟随焦点）承载系统输入法；winit OHOS 后端把预编辑/commit 转为 `WindowEvent::Ime(Preedit/Commit/Enabled/Disabled)` 喂给 winc-app 既有 IME 消费逻辑（ImeState/候选定位/编辑器插入路径全部复用）；`set_ime_cursor_area` 反向驱动隐藏输入框位置以定位候选窗。**该里程碑第一个任务是 SDK 能力验证 spike**：确认 TextInput 在预编辑期的可观测行为（onChange/文本合成可见性）与硬件键盘直通，以 SDK d.ts 与真机日志为准。
- **Rationale**: winc-app 的 IME 消费面（Preedit 内联渲染、按焦点路由 commit、`takes_text()` 门控、光标区上报）已完整存在且平台无关，OHOS 只需供给事件；候选窗由系统输入法提供（上游无自绘候选 UI）。TextInput 承载是 tao/eframe-ohos 先例路线；预编辑可观测性是唯一不确定点，spike 前置以尽早暴露风险（评估报告 R2）。
- **Alternatives considered**: 系统输入法框架自定义编辑通道（若 spike 发现 TextInput 预编辑不可分辨则升级到此路线）；首版仅英文输入（用户已确认 P1 含中文）。

### D7: 工作区移植策略 — 工程内 vendor 闭包 + cfg 门控 fork，上游只读

- **Decision**: `Winc-dev/` 保持只读；P1 将 winc-app 及其依赖闭包（winc-editor/winc-core/winc-search/winc-preview/winc-config/winc-backend/winc-typeset/winc-i18n 等）vendor 到 `entry/src/main/cpp/winc/` 为 fork，做两类 cfg 手术：① 桌面 Linux 依赖（zbus/wayland-client/wayland-backend/x11-dl/portal）在 ohos 下排除（`all(target_os="linux", target_env="ohos")` 反向门控，P0 M6 同款手法）；② 非 P1 模块（updates/shell_command/trash/askpass/relaunch 等桌面能力）ohos 下 stub 化。闭包边界以"winc-app 可编译运行"为准，M0 产出精确清单。
- **Rationale**: P0 已验证 vendor + cfg 门控 + standalone Cargo.toml 的模式（M6/M7）；winc-app 的平台模块本来就是 lib.rs 级 cfg 门控（macos.rs/windows.rs/wayland.rs/x11.rs/portal.rs），加 ohos 分支符合上游结构。fork 内每处改动登记补丁清单（沿 P0 进度文档惯例），保证可 rebase。
- **Alternatives considered**: 跨 workspace path 依赖直接引 `Winc-dev/`（上游只读约束下无法做 cfg 手术，且桌面依赖会被拉入编译）；提交上游 cfg 门控（长期目标，不阻塞 P1）。

### D8: 搜索 — winc-search 原样接入

- **Decision**: winc-search 原样编译进闭包（探查确认纯 CPU/IO、无进程生成、4 线程 cap），接入走 winc-app 既有搜索 UI 与 `Searcher`/`Scope`/`Budget` API；无移植代码。
- **Rationale**: 探查确认平台耦合为零；远程搜索协议（winc-server）不在 P1 范围，本地 `Scope::Tree` 路径即所需。
- **Alternatives considered**: 无（无需替代方案，仅需编译与真机验证）。

### D9: 预览 — 图片 + Markdown 走纯 Rust 路径，PDF 明确不支持

- **Decision**: winc-preview 的图片（png/zune-jpeg/gif/webp，无 `image` crate 依赖）与 Markdown（pulldown-cmark）路径原样编译接入；PDF 预览在 OHOS 上**明确不支持**（上游本就仅 macOS/Windows 系统渲染器，Linux 同样不支持），docx/epub/latex/xlsx 不在 P1 范围。
- **Rationale**: 探查确认核心路径纯 Rust 可移植；平台耦合仅在 macOS（objc2）与 Windows（windows crate）的 PDF/ImageIO 加速分支，ohos cfg 天然排除。
- **Alternatives considered**: OHOS PDF 渲染方案（P2+ 再评估，spec 未要求）。

### D10: 文件监听 — notify 8 inotify 后端（P0 已验证底层通路）

- **Decision**: winc-editor 的 `Watcher`（`workspace/watch.rs`）本地路径走 notify 8 的 Linux inotify 后端；M0 验证 notify 8 在 `aarch64-unknown-linux-ohos` 可编译，若失败则回退为该 Watcher 提供最小 inotify 实现（P0 M5 已验证原始 inotify 三事件通路）。
- **Rationale**: 上游本地监听本就走 notify（Linux 用 inotify）；P0 证明内核 inotify 在授权目录内可用。winc-watch 独立进程 crate 不引入（无 exec）。
- **Alternatives considered**: 轮询（性能与及时性差，仅作最后兜底）。

### D11: 授权与最近工作区持久化 — ArkTS dataPreferences + 系统持久授权记录

- **Decision**: 授权语义依赖系统 `persistPermission` 记录（对重装保留、卸载清除，P0 M5 已验证）；应用侧"最近工作区路径"由 ArkTS dataPreferences 持久化（P0 踩坑：`@State` 不跨进程重启），启动时恢复侧栏工作区；winc-config 的 recents 等走 Rust 沙箱既有持久化，两处各司其职。
- **Rationale**: 授权记录系统侧已持久，应用侧仅需记住"上次打开的目录路径"；路径字符串即可（重装后 persistPermission 仍有效，路径可直接访问）。
- **Alternatives considered**: 全部走 Rust 侧配置（授权 URI 与路径映射在 ArkTS 侧产生，跨 NAPI 持久化徒增复杂度）。

## Data Model

### 关键实体（spec 级，实现归各模块）

- **事件信封 Envelope**（上游既有）：`{to: Recipient, event: UserEvent}`，winit EventLoopProxy 传输；OHOS 下 Picked/PickFailed/IME 结果经此回投。
- **授权工作区 AuthorizedWorkspace**：授权目录真实路径（如 `/storage/Users/currentUser/...`）+ 最近打开时间；持久化于 ArkTS dataPreferences；一个实例一个当前工作区，支持恢复。
- **编辑会话 EditingSession**（上游既有 winc-editor）：Rope 文本、文件路径、未保存标记、光标/选区/滚动位；外部变更提示状态（watcher 事件驱动）。
- **ImeSession**（上游既有 ImeState 扩展）：预编辑串、组合起点、候选光标矩形、allowed 门控；OHOS 桥维护隐藏输入框与编辑区焦点的对应关系。
- **注入事件队列**（winit OHOS 后端内部）：C ABI 注入的原始事件（surface 生命周期/touch/mouse/key/IME/pick 结果）→ 转换为 winit 事件流；队列需支持"surface 就绪前缓冲"。
- **SearchResultSet**（上游既有 winc-search）：文件内匹配位置列表 / 工程内"文件→命中行"映射，驱动高亮与跳转。

### 状态流转

- 应用启动：ArkTS onWindowStageCreate → NAPI startApp → Rust 线程 `winc_app::run()` → EventLoop 泵启动 → surface attach → Resumed → 窗口创建 → 渲染器创建 → 首帧。
- pick 流转：UI 动作 → `App::pick(kind)` ohos 分支 → NAPI → ArkTS Picker 弹窗 → 路径 + persistPermission → 回投 `UserEvent::Picked` → `on_picked` → 打开/保存。
- IME 流转：编辑区获焦 → `set_ime_allowed(true)` → 显示隐藏 TextInput → 预编辑/commit 事件 → `WindowEvent::Ime` → ImeState 更新 → 内联渲染/插入 → 光标矩形 → `set_ime_cursor_area` → 候选窗跟随。

## Contracts & Interfaces

### C ABI（render_bridge.h 扩展，与 Rust `#[no_mangle] extern "C"` 一一对应）

| 分组 | 函数（语义） | 方向 |
|---|---|---|
| 生命周期 | app 启动（携带 ArkTS 上下文）、app 停止 | C++ → Rust |
| surface | attach/detach/surfaceChanged（复用 P0 M3 语义 + surfaceDirty） | C++ → Rust |
| 指针事件 | touch/mouse 注入（P0 既有，转交 winit 后端消费） | C++ → Rust |
| 键盘事件 | key 注入（scancode/修饰键/文本） | C++ → Rust |
| IME | ime enable/disable、preedit、commit、cursor area 请求 | 双向 |
| pick | pick 请求发起、pick 结果回投 | 双向 |
| present | snapshot 像素上屏（cpui-render fork → xcomp，P0 既有 render_text 链路演进） | Rust → C++ |
| 探针 | 版本/状态查询（P0 既有） | C++ → Rust |

### NAPI 导出（napi_init.cpp → types/libentry/Index.d.ts）

- app 生命周期（startApp/stopApp）、键盘事件注入、pick 编排（pickFolder/pickFile/saveFile 回调式）、IME 状态同步、状态查询（版本/运行态）。
- ArkTS 侧全部返回值显式类型标注（P0 踩坑：`arkts-no-any-unknown`）。

### winit fork 契约

- 公共 API 与上游 0.30.13 完全一致（winc-app 零感知）；OHOS 后端内部入口仅暴露给 winc-ohos 胶水层消费（事件注入/窗口 attach/proxy 创建）。
- 补丁纪律：所有改动收敛在 `platform_impl/ohos/`（新增）+ 最小必要的构建门控，登记补丁清单。

### ArkTS 壳契约（Index.ets 精简后）

- 全屏 XComponent（layoutWeight 占满，P0 踩坑：不能用 flexGrow）承载渲染；
- 隐藏 TextInput（IME 承载，不参与视觉布局）；
- Picker/授权编排（复用 P0 M5 的 DocumentViewPicker + persistPermission + fileUri 转路径链路）；
- dataPreferences 读写最近工作区；
- P0 Spike 测试面板移除（探针按钮按调试需要可编译期开关保留）。

### 验收证据契约（沿 P0 方法论）

- hilog（tag `winc.p1`，domain 0x0057）事件/性能日志；
- a11y 树文本提取（锁屏/遮挡不受影响）+ 截图 + 像素 diff（闪烁/帧内容比对）；
- 后台流式 hilog 采集（人工全屏切换等场景）；
- faultlogger 无新崩溃条目为硬门槛。
