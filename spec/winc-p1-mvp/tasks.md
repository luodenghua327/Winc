# Tasks: Winc 鸿蒙 PC 移植 P1 MVP

**Input**: Design documents from `spec/winc-p1-mvp/`
**Prerequisites**: plan.md (required), spec.md (required for user stories)

**Tests**: 本清单不包含独立测试任务；每个用户故事以真机验收任务收尾（P0 沉淀的 hilog/a11y/截图/像素 diff 方法论）。

> **验收环境策略（2026-12-05 用户确认，第二次修订）**：曾计划以 2in1 模拟器（MateBook Pro1 @ 127.0.0.1:5555）承载功能验收以保护真机屏幕，但实测模拟器上应用窗口内容区**纯黑不渲染**（Winc 自绘路径在模拟器虚拟显示管线上走不通，证据 `docs/p1_emu_*.jpeg`）。用户确认**全部验收改回真机**（HUAWEI MateBook Pro S，无线 `192.168.31.137:38689` / USB `8AB0226815000785`），并接受亮屏取证成本。真机证据仍以 hilog 为主、截图为辅，减少不必要的亮屏时间。

**Organization**: 任务按用户故事分组（US1–US7），对应 plan.md 里程碑 M0–M9 的映射关系在各阶段标注。

## Format: `[ID] [P?] [Story] Description`

- **[P]**: 可并行（不同文件、无依赖）
- **[Story]**: 所属用户故事（US1–US7）
- 描述含精确文件路径

## Path Conventions

- 工程根：`D:\MyApplication`（下文路径均相对工程根）
- Rust fork/vendor：`entry/src/main/cpp/`
- ArkTS 壳：`entry/src/main/ets/pages/Index.ets`
- 文档：`docs/`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: P1 动工前的备份、文档骨架与源码获取（对应 plan.md M0 前置）

- [x] T001 备份 P1 将修改的文件到 docs/.backup-p1/（entry/src/main/cpp/CMakeLists.txt、napi_init.cpp、render_bridge.h、xcomp.cpp、xcomp.h、entry/src/main/ets/pages/Index.ets、cpui-render fork 当前基线清单）
- [x] T002 [P] 创建 docs/P1-进度.md 骨架（M0–M9 章节框架 + 踩坑记录模板 + 验证命令速查节，沿 docs/P0-进度-Windows阶段.md 体例）
- [x] T003 [P] 获取 winit 0.30.13 源码并初始化 fork 到 entry/src/main/cpp/winit/（来源为本地 cargo 缓存或离线源码包，禁止改写 Winc-dev/；同时创建 entry/src/main/cpp/winit/PATCHES.md 补丁清单文件）

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: winc-app 依赖闭包在 OHOS target 的编译基线（对应 plan.md M0，决策 D7/D10）

**⚠️ CRITICAL**: 本阶段未完成前任何用户故事不能开始

- [x] T004 依赖闭包测绘：从 Winc-dev/crates/winc-app/Cargo.toml 出发列出 P1 必需 crate 闭包（winc-app/winc-editor/winc-core/winc-search/winc-preview/winc-config/winc-backend/winc-typeset/winc-i18n/winc-icons/winc-version/winc-emoji/winc-syntax 等），标注每个 crate 的平台依赖面，测绘结果写入 docs/P1-进度.md M0 节
- [x] T005 按 T004 清单 vendor 闭包到 entry/src/main/cpp/winc/（重写 standalone Cargo.toml，沿 P0 M7 手法；Winc-dev/ 全程只读）
- [x] T006 cfg 手术两类：① 桌面 Linux 依赖（zbus/wayland-client/wayland-backend/x11-dl/portal）在 vendored 源码中做 ohos 反向门控（`all(target_os="linux", target_env="ohos")` 排除，P0 M6 同款手法）；② 非 P1 模块（updates/shell_command/trash/askpass/relaunch 等桌面能力）ohos 下 stub 化；每处改动登记进 entry/src/main/cpp/winc/PATCHES.md
- [x] T007 编译基线验证：cargo build --target aarch64-unknown-linux-ohos（在 entry/src/main/cpp/winc/ 顶层）零错误通过；同轮验证 notify 8（inotify 后端）、winc-search、winc-preview 在 ohos target 的编译；若 notify 编译失败，按 plan.md D10 回退方案为 winc-editor Watcher 准备最小 inotify 实现并记录

**Checkpoint**: winc-app（裁剪后）交叉编译通过，补丁清单成文——用户故事可开始

---

## Phase 3: User Story 1 - 真实 Winc 界面运行（事件循环 + UI 骨架）(Priority: P1) 🎯 MVP

**Goal**: winit OHOS 后端 + 窗口呈现 + 真实 winc-app UI 上机（plan.md M1–M3，决策 D1–D4）
**Independent Test**: 真机启动见真实 Winc 编辑器界面，键鼠/触摸响应正确，窗口缩放/全屏切换 5 次无崩溃

- [x] T008 [US1] 实现 winit fork 的 platform_impl/ohos 后端骨架：entry/src/main/cpp/winit/（EventLoop 事件队列+泵+唤醒、EventLoopProxy 跨线程 user event、Window 抽象：surface attach/尺寸/DPI/request_redraw/set_ime_allowed/set_ime_cursor_area 占位；公共 API 与上游 0.30.13 一致；改动登记进 PATCHES.md）
- [x] T009 [US1] 实现 winc-ohos 胶水层 app 启动与事件注入消费：entry/src/main/cpp/winc-ohos/src/（专用 Rust 线程执行 winc_app::run()、surface/生命周期/键鼠/触摸事件从 C ABI 队列转交 winit 后端、surface 先于 run 启动的队列缓冲）
- [x] T010 [US1] cpui-render fork OHOS 窗口呈现接线：entry/src/main/cpp/cpui-render/src/renderer.rs 及新增 ohos 呈现接线（with_font_system 在 ohos cfg 下接收 winit 窗口、内部持 offscreen 渲染器、draw() 产出 snapshot 后经 C ABI 调 xcomp buffer 管理上屏；复用 P0 修复轮的 buffer 引用持有 + surfaceDirty 失效逻辑；改动登记补丁清单）
- [x] T011 [US1] 扩展 C++ 桥与 NAPI：entry/src/main/cpp/xcomp.cpp、entry/src/main/cpp/napi_init.cpp、entry/src/main/cpp/render_bridge.h、entry/src/main/cpp/types/libentry/Index.d.ts（新增：startApp/stopApp 生命周期导出、键盘事件注入链 ArkTS→NAPI→C ABI、生命周期注入 Resumed/Suspended/Focused/CloseRequested）
- [x] T012 [US1] 精简 ArkTS 壳：entry/src/main/ets/pages/Index.ets（全屏 XComponent layoutWeight 占满、P0 Spike 测试面板移除为编译开关、onWindowStageCreate→startApp 接线、键盘事件 ArkTS 侧捕获转发）
- [x] T013 [US1] US1 真机集成验收：devecocli build + run 部署真机，验证真实 Winc UI 上屏、鼠标/键盘/触摸交互、窗口化↔全屏切换 5 次无崩溃（faultlogger 零新增）、性能基线（稳态 fps、冷启动）记录进 docs/P1-进度.md

**Checkpoint**: 真实 Winc 界面在真机可交互运行——US2/US3 可开始

---

## Phase 4: User Story 2 - 打开工程文件夹并浏览目录树 (Priority: P1)

**Goal**: Picker 授权产品化 + 目录树 + 重启恢复（plan.md M4 前半，决策 D5/D11）
**Independent Test**: 选 500+ 文件工程文件夹出完整目录树；重启免重新授权

- [X] T014 [US2] 实现 App::pick 的 ohos 分支：entry/src/main/cpp/winc/crates/winc-app/src/app/workspace/files.rs（pick 请求经 NAPI 发起、结果回投 UserEvent::Picked/PickFailed；与 macOS/Linux/Windows 分支同级；下游 on_picked/save_picked 零改动；登记补丁清单）
- [X] T015 [US2] 实现 ArkTS Picker 编排与 C ABI/NAPI pick 通道：entry/src/main/ets/pages/Index.ets、entry/src/main/cpp/napi_init.cpp、entry/src/main/cpp/render_bridge.h（DocumentViewPicker 文件夹选择 + persistPermission + fileUri 转真实路径，复用 P0 M5 已验证链路；授权失败/用户取消的降级处理）
- [X] T016 [US2] 最近工作区持久化与恢复：entry/src/main/ets/pages/Index.ets（dataPreferences 存取最近授权工作区路径，启动时恢复侧栏工作区）
- [X] T017 [US2] US2 真机验收：500+ 文件/8 层深链工程目录树加载（cap 截断保护）、重启后授权与目录树恢复、系统侧撤销授权后的降级提示；证据（a11y/截图/hilog）归档 docs/

**Checkpoint**: 工程文件夹可打开、浏览、重启恢复——US3 可开始

---

## Phase 5: User Story 3 - 打开、编辑与保存文件 (Priority: P1)

**Goal**: 编辑闭环 + 文件监听（plan.md M4 后半，决策 D10/D11）
**Independent Test**: 打开中等源码文件→修改→Ctrl+S→外部工具核验盘上内容一致

- [X] T018 [US3] 打开与编辑接线验证：目录树点击→文件加载进编辑区（行号/换行正确）→键盘编辑（输入/删除/光标/选择）在真机可操作（winc-editor 既有能力，验证集成而非重写）
- [X] T019 [US3] 保存链路验证：Ctrl+S 未保存标记清除、写回授权目录原路径（save_picked 另存路径）、保存后用设备侧工具核验内容一致
- [X] T020 [US3] watcher 接入与外部变更提示：entry/src/main/cpp/winc/crates/winc-editor/src/workspace/watch.rs 接线验证（notify 8 inotify 在授权目录运行时生效；编辑器外修改文件→提示/刷新，不静默覆盖）
- [X] T021 [US3] US3 边界验收：超大文件（数十 MB）加载不冻结不 OOM、二进制文件不渲染乱码正文、文件被删除/占用时明确提示且不丢已编辑内容；证据归档 docs/

**Checkpoint**: 打开→编辑→保存闭环成立——US4–US7 可并行开始

---

## Phase 6: User Story 4 - 语法高亮 (Priority: P2)

**Goal**: 真实编辑器视图高亮验证（plan.md M5，决策 D8 同款"原样接入"思路）
**Independent Test**: 打开含跨行块注释的 Rust/TS 文件，着色正确且跨行连续

- [X] T022 [US4] US4 真机验收：.rs/.ts 文件多色高亮（关键字/字符串/注释按上游配色）、跨行块注释/多行字符串 LineState 着色连续、滚动无高亮错位；截图留证 docs/

---

## Phase 7: User Story 5 - 基础中文输入 IME (Priority: P2)

**Goal**: IME 基础闭环（plan.md M6，决策 D6）
**Independent Test**: 拼音输入"预编辑→候选→上屏"闭环，候选窗跟随光标

- [X] T023 [US5] IME SDK 能力 spike：验证隐藏 TextInput 预编辑期可观测行为（onChange/文本合成可见性）与硬件键盘直通通道（以 API 26 SDK d.ts + 真机 hilog 为准）；结论与所选桥接形态写入 docs/P1-进度.md（若 TextInput 预编辑不可分辨，按 plan.md D6 升级到系统输入法框架通道再继续）
- [X] T024 [US5] 实现 IME 桥全链：entry/src/main/ets/pages/Index.ets（隐藏 TextInput 承载）、entry/src/main/cpp/napi_init.cpp、entry/src/main/cpp/render_bridge.h、entry/src/main/cpp/winit/（ohos 后端 WindowEvent::Ime(Preedit/Commit/Enabled/Disabled) 转换 + set_ime_cursor_area 反向驱动隐藏输入框定位）、winc-app 既有 ImeState 消费路径复用验证
- [X] T025 [US5] US5 真机验收：中文拼音预编辑内联显示、选词上屏、光标推进、候选窗跟随光标位置、中英文输入法切换互不干扰；证据归档 docs/

---

## Phase 8: User Story 6 - 文件内与工程内搜索 (Priority: P2)

**Goal**: winc-search 真机验证（plan.md M7，决策 D8）
**Independent Test**: 500 文件工程内搜索常见标识符 3s 内出正确结果

- [X] T026 [US6] 文件内搜索真机验收：触发搜索→输入关键词→匹配高亮→逐个跳转（winc-app 既有搜索 UI，验证集成）
- [X] T027 [US6] 工程内搜索真机验收：500 文件级工程递归搜索 3s 内返回、结果面板命中文件/行列表、点击跳转对应位置；证据归档 docs/——通过（2026-12-06）：p1_ws_500 工程内 lorem 搜索 T0+0.82s 即出完整 504/504 结果（基线 grep 实测一致）、ENTER 跳转 file_000.txt:2（5 selected）；前置修复 IME 挂载时 ENTER 被吞（imeEnter 全链注入，winit/PATCHES.md 行 11-12）；证据 docs/t27_*.jpeg ×9 + p1_t27_search_hilog.txt

---

## Phase 9: User Story 7 - Markdown 与图片预览 (Priority: P3)

**Goal**: winc-preview 纯 Rust 路径真机验证（plan.md M8，决策 D9）
**Independent Test**: README.md 预览结构正确；PNG 打开显示图像

- [X] T028 [US7] Markdown 预览真机验收：.md 文件切换预览，标题/列表/代码块/链接文本渲染正确（pulldown-cmark 路径）；PDF 类型给出明确不支持提示——通过（2026-12-06）：README.md 预览全结构渲染正确（标题/双列表/代码块/行内样式/引用/蓝色链接），真二进制 PDF 走 Unsupported 占位提示 + 四操作按钮（pdf::supported()=false on ohos）；踩坑：Editor 上下文 ctrl+p/ctrl+e 遮蔽致 QuickOpen 不可用（两次缓冲区污染均以 Reload All from Disk 恢复）、Ctrl+Shift+V 未触发（用标签栏眼睛段切换）；证据 docs/t28_12..15_*.jpeg + p1_t28_preview_hilog.txt
- [X] T029 [US7] 图片预览真机验收：PNG/JPEG/GIF/WebP 打开显示图像内容（非乱码）；证据归档 docs/——通过（2026-12-06）：800×600 大字验证图四格式全渲染（PNG OK/JPG OK/GIF OK/WEBP OK，OCR 全读出=非乱码），状态栏元数据 800x600+大小+格式逐格式正确；watcher 自动刷新（img_* 四行 push 后即现于树）；证据 docs/t29_01..04_*.jpeg + t28_16_tree_refresh.jpeg

---

## Phase 10: Polish & Cross-Cutting Concerns

**Purpose**: 回归、补丁集整理与文档（plan.md M9）

- [X] T030 P1 回归测试套执行：全屏↔窗口化连续 5 次切换（faultlogger 零新增）、稳态帧率与冷启动复测（对照 SC-003/SC-004）、按键→帧更新主观无延迟、SC-001~SC-007 逐条核对，结果记入 docs/P1-进度.md——完成（2026-12-06）：6 次全屏切换 6 次 surface changed/PID 恒定/faultlog 零新增（SC-007）；冷启动 292/274ms ≤1s（SC-004）；拖拽 66.5fps fail=0 ≥45（SC-003）；SC-001~007 七条全过（核对表见 P1-进度.md M9 T030 节）；证据 docs/t30_01/03/04/09_*.jpeg + p1_t30_regression_hilog.txt
- [X] T031 [P] 补丁集整理：核查三个 fork（entry/src/main/cpp/winit/PATCHES.md、entry/src/main/cpp/cpui-render/ 补丁清单、entry/src/main/cpp/winc/PATCHES.md）为可 rebase 状态（cfg 门控纪律、无越界改动、Winc-dev/ 零污染复核）——核查完成：winc 40 处差异全部登记、winit src 纯新增 1519 行零删改、cpui-render 登记行逐条在场、Winc-dev 零污染（最新 mtime=2026-12-03 检出时间戳）；结果记入 docs/P1-进度.md M9
- [X] T032 [P] 撰写 docs/P1-结论.md（各里程碑结论、性能数据、遗留项清单、P2 输入建议，沿 docs/P0-结论.md 体例）——完成（2026-12-06）：docs/P1-结论.md 定稿（M0–M9 结论速览 + SC-001~007 核对表 + 性能数据 P0 对照 + P2 必做/建议/遗留 + GPL 合规）
- [X] T033 遗留清理：getContext(this) deprecated 警告清理（P0 遗留，换 UIContext 途径）、cpui-render fork if-let 不可反驳警告 cfg 门控（P0 遗留）——完成：cpui-render 3 警告 2026-12-05 消除（match/let 重写，双平台 0 警告）；getContext 3 调用点 2026-12-06 换 getUIContext().getHostContext()（守卫分支防悬空），真机冒烟通过（startApp status=0/present #1 +91ms/工作区恢复无白屏），deprecate 警告清零；证据 docs/t33_01_boot_smoke.jpeg + p1_t33_ctx_hilog.txt

---

## Phase 11: Verification

<!-- verification_scope: build-only -->

**Purpose**: 构建 + 部署验证（UI 验证已按用户选择排除）

- [x] T034 构建工程并修复编译错误（devecocli build；修复→重建循环直至成功）
- [x] T035 部署应用到真机（devecocli run --skip-build，设备 8AB0226815000785）

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: 无依赖，T001 完成后 T002/T003 可并行
- **Foundational (Phase 2)**: T004→T005→T006→T007 严格串行；阻塞所有用户故事
- **US1 (Phase 3)**: 依赖 T003 + T007（winit fork 源 + 编译基线）；T008→T009→T010→T011→T012→T013 串行（阻塞链）
- **US2 (Phase 4)**: 依赖 US1 完成（T013）；T014/T015 并行后 T016→T017
- **US3 (Phase 5)**: 依赖 US2 完成（T017）；T018→T019→T020→T021
- **US4–US7 (Phase 6–9)**: 各自依赖 US3 完成（T021）；四个故事之间可并行
- **Polish (Phase 10)**: 依赖全部用户故事完成；T031/T032 可并行
- **Verification (Phase 11)**: 依赖 Polish 完成

### User Story Dependencies

- **US1 (P1)**: Foundational 后立即可做，无跨故事依赖——MVP 核心
- **US2/US3 (P1)**: 依次依赖 US1（真实 UI 是载体）
- **US4–US7 (P2/P3)**: 依赖 US3（编辑流成立）；故事间相互独立可并行

### 📊 Dependency Graph

```mermaid
graph TD
    T001-->T002
    T001-->T003
    T004-->T005-->T006-->T007
    T003-->T008
    T007-->T008
    T008-->T009-->T010-->T011-->T012-->T013
    T013-->T014
    T013-->T015
    T014-->T016-->T017
    T015-->T016
    T017-->T018-->T019-->T020-->T021
    T021-->T022
    T021-->T023-->T024-->T025
    T021-->T026-->T027
    T021-->T028
    T021-->T029
    T022-->T030
    T025-->T030
    T027-->T030
    T029-->T030
    T030-->T031
    T030-->T032
    T030-->T033
    T031-->T034
    T032-->T034
    T033-->T034
    T034-->T035
```

### ⚡ Parallel Execution Guide

| Phase | Tasks | Required Files | Execution Notes |
|---|---|---|---|
| Setup | T002 ∥ T003 | docs/P1-进度.md；entry/src/main/cpp/winit/ | T001 备份完成后即可并行 |
| Foundational | —（串行） | entry/src/main/cpp/winc/ | T004→T007 闭包测绘到编译必须串行 |
| US1 | —（串行阻塞链） | winit/、winc-ohos/、cpui-render/、xcomp.cpp、Index.ets | 每步真机可见进展，一次通过成本最低 |
| US2 | T014 ∥ T015 | winc/.../files.rs；Index.ets、napi_init.cpp | Rust 分支与 ArkTS 通道不同文件可并行，T016 汇合 |
| US4–US7 | T022 ∥ T023–T025 ∥ T026–T027 ∥ T028–T029 | 各故事验证面独立 | 四故事文件面基本不相交，可全并行 |
| Polish | T031 ∥ T032 | 三个 PATCHES.md；docs/P1-结论.md | 回归 T030 完成后并行 |

---

## Parallel Example

```bash
# Setup 阶段：T001 备份完成后并行启动两个任务
Task: "T002 [P] 创建 docs/P1-进度.md 骨架"
Task: "T003 [P] 获取 winit 0.30.13 源码并初始化 fork 到 entry/src/main/cpp/winit/"

# US2 阶段：Rust 分支与 ArkTS/NAPI 通道不同文件，可并行
Task: "T014 [US2] 实现 App::pick 的 ohos 分支 (entry/src/main/cpp/winc/crates/winc-app/src/app/workspace/files.rs)"
Task: "T015 [US2] 实现 ArkTS Picker 编排与 C ABI/NAPI pick 通道 (Index.ets、napi_init.cpp、render_bridge.h)"
# 汇合：T016 持久化恢复（依赖 T014+T015）

# US4–US7 阶段：四个故事文件面不相交，可全并行
Task: "T022 [US4] 语法高亮真机验收"
Task: "T023 [US5] IME SDK 能力 spike"
Task: "T026 [US6] 文件内搜索真机验收"
Task: "T028 [US7] Markdown 预览真机验收"
```

---

## Implementation Strategy

### MVP First (US1 Only)

1. Setup + Foundational（编译基线是最大风险前置）
2. US1 完成 = 真实 Winc UI 上机（P1 最大工程项落地）
3. **STOP and VALIDATE**: 全屏切换回归 + 性能基线
4. 后续故事在此地基上增量交付

### Incremental Delivery

US1 → US2 → US3（P1 核心闭环"可日常编辑单项目"）→ US4–US7（并行增强）→ 回归与文档

### Suggested MVP Scope

若需提前止损：US1+US2+US3 即构成"可编辑单项目"的最小 MVP（对应评估报告 P1 验收句）；US4（高亮）成本极低建议随包；US5–US7 可裁剪到 P1.5。

---

## Notes

- [P] 任务 = 不同文件、无未完成依赖
- 每个用户故事的真机验收任务是该故事完成判据（hilog/a11y/截图证据归档 docs/）
- 所有 fork 改动必须同步登记 PATCHES.md（rebase 纪律）
- Winc-dev/ 全程只读；GPL 产物不分发
- P0 已验证能力不重复验证，仅集成回归

---

## Summary Report

| 维度 | 数值 |
|---|---|
| 总任务数 | **35**（T001–T035） |
| Setup | 3（含 1 组可并行） |
| Foundational | 4（串行阻塞链） |
| US1（MVP 核心） | 6 |
| US2 | 4 |
| US3 | 4 |
| US4 | 1 |
| US5 | 3 |
| US6 | 2 |
| US7 | 2 |
| Polish | 4（含 1 组可并行） |
| Verification | 2（build-only：构建+部署） |
| 可并行机会 | Setup 内 1 组、US2 内 1 组、US4–US7 四故事全并行、Polish 内 1 组 |
| 独立测试判据 | 每故事末尾真机验收任务（T013/T017/T021/T022/T025/T027/T029） |
| MVP 裁剪建议 | US1+US2+US3(+US4) = "可日常编辑单项目" |
