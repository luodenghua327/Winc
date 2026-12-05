# Winc 移植 HarmonyOS 7 可行性评估报告

| 项目 | 内容 |
| --- | --- |
| 评估对象 | [Winc](https://github.com/luodenghua327/Winc)（上游 [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc)） |
| 评估版本 | `dev` 分支，commit `b44fe93`，VERSION `0.2.441` |
| 目标平台 | HarmonyOS 7（API 26），PC / 2in1 形态 |
| 评估日期 | 2026-12-04 |
| 评估结论 | 技术可行，属于"平台层重写 + 功能裁剪"，而非重新编译；建议锁定鸿蒙 PC |

---

## 1. 摘要

Winc 是以 Rust 2024、`winit 0.30`、`softbuffer`、`swash` 和自研 CPU 渲染 UI 库 CPUI 构建的桌面编辑器，纯软件渲染、自绘界面。该技术选型与鸿蒙的匹配度高于多数跨平台 GUI 项目：

1. **Rust 工具链已就绪**：`aarch64-unknown-linux-ohos` / `x86_64-unknown-linux-ohos` 已由 Rust 官方提供 Tier 2（含 Host Tools）支持，标准库预编译，`target_os = "linux"`、`target_env = "ohos"`。
2. **渲染路径简单**：CPU 合成只依赖一块可写像素缓冲，鸿蒙的 `XComponent` + `OHNativeWindow` 可以低成本承接，不需要 GPU 后端。
3. **窗口层是主要工作量**：`winit` 上游没有合并鸿蒙后端，但 Tauri 的 `tao`（winit 分支）已于 2026-06 合并鸿蒙支持，且已有 Tauri、SolidCraft 等真机移植先例，可复用其实现。
4. **进程沙箱是最硬的功能边界**：HarmonyOS 普通应用禁止随意 `fork + exec`，导致本地终端（shell）、外部语言服务器（LSP）、外部格式化工具（rustfmt / Prettier / Black）无法按原方案工作，必须替换或砍掉。
5. **文件访问需改造**：仅 PC / 2in1 开放"选择文件夹 + 持久化授权"，手机 / 平板只支持单文件授权，且应用无法任意读取沙箱外目录。

综合判断：

- **鸿蒙 PC 上做 MVP（编辑器主流程）**：可行，预计 3–5 个月。
- **接近全功能**：9–12 个月，且终端、外部 LSP、外部格式化无法等价恢复。
- **手机 / 平板**：不建议，文件授权模型与 IDE 形态冲突。

---

## 2. 评估范围与假设

### 2.1 范围内

- Winc 客户端主体（`winc-app`、`cpui`、`cpui-render`、`winc-editor`、`winc-core` 等）在鸿蒙原生应用中运行。
- 窗口、事件、输入法、剪贴板、文件选择、字体、文件系统、子进程等平台能力适配。
- 构建、打包、签名、分发与许可合规的初步评估。

### 2.2 范围外

- 具体代码级补丁与逐文件迁移清单。
- 鸿蒙应用市场上架审核结论。
- 服务端 / 远程主机侧改造的详细设计。
- 性能的最终实测数据（本报告给出验证方法与指标，不含真机数据）。

### 2.3 关键假设

- 目标是**普通三方应用**（非系统应用、非受邀应用），不具备受限权限。
- 目标设备为鸿蒙 PC（2in1），具备鼠标、键盘、窗口化桌面环境。
- 团队具备 Rust 与鸿蒙 NDK / ArkTS 开发经验。

---

## 3. 目标平台现状

| 项目 | 现状 |
| --- | --- |
| 系统版本 | HarmonyOS 7 对应 API 26，2026-09 正式发布 |
| 开发套件 | DevEco Studio 26.0.0、HarmonyOS SDK 26.0.0.105 |
| PC 形态 | MateBook Pro 等设备已运行 HarmonyOS 7.0（OpenHarmony 7.0），aarch64 / x86_64 |
| 生态占比 | API 26 设备占比仍较低（公开数据约 4.65%），商业回报需单独评估 |
| 应用模型 | Stage 模型，沙箱隔离，HAP 签名安装 |
| 原生窗口 | `XComponent`（SURFACE / TEXTURE）提供 `OHNativeWindow`，支持自绘渲染与触摸/鼠标事件 |
| 文件访问 | Picker + `persistPermission`；文件夹选择与持久化仅 PC / 2in1 开放 |
| 子进程 | 官方 FAQ：限制普通应用直接 Fork；手机不允许普通应用创建进程 |

本工程当前配置已与目标一致：`targetSdkVersion` / `compatibleSdkVersion` 为 `26.0.0`，`deviceTypes` 包含 `phone`、`tablet`、`2in1`。参见 [`build-profile.json5`](../build-profile.json5) 与 [`entry/src/main/module.json5`](../entry/src/main/module.json5)。

> 说明：本机当前未安装 Rust 工具链（`rustc` 不存在），P0 阶段第一步需准备 rustup 与 OHOS target。

---

## 4. 被测项目画像

### 4.1 规模

| 指标 | 数值 |
| --- | --- |
| Rust 源码行数（`crates` + `xtask`） | 约 477,728 行 |
| `.rs` 文件数 | 1,379 |
| workspace crate 数 | 18（`winc-app`、`winc-editor`、`winc-core`、`winc-lsp`、`winc-pty`、`winc-server`、`winc-preview` 等） |
| Rust edition / MSRV | 2024 / 1.89 |
| 许可 | GPL-3.0-or-later |

### 4.2 平台耦合面（文本匹配统计，近似值）

| 依赖面 | 规模 | 含义 |
| --- | --- | --- |
| `winit::` 引用 | 336 处 / 130 个文件 | 窗口、事件、DPI、IME、窗口句柄强耦合 |
| IME 相关引用 | 224 处 / 44 个文件 | 自绘文本输入、预编辑、候选、光标矩形 |
| `std::process::Command` / `Command::new` | 数十处 | 依赖外部可执行文件 |

### 4.3 外部进程依赖清单

| 功能 | 现状实现 | 鸿蒙可用性 | 处理方式 |
| --- | --- | --- | --- |
| Git | 调用 `git` CLI（`winc-editor/src/git`、`winc-app/src/app/snapshot/git` 等） | 不可用 | 改 gitoxide / libgit2 内嵌 |
| 终端 | 独立 `winc-pty` 进程 + `openpty` + `exec` shell | 不可用 | 本地终端放弃；可提供远程 SSH 终端 |
| LSP | 启动外部语言服务器（`winc-lsp`） | 不可用 | 关闭模块或内嵌受限能力 |
| 格式化 | 调用 rustfmt / Prettier / Black 等 | 不可用 | 关闭模块或后续做内嵌方案 |
| HTTP / AI / 更新 | 调用 `curl` | 不可用 | 改 reqwest / 系统网络栈 |
| SSH 远程 | 调用 `ssh` | 不可用 | 改 russh（纯 Rust） |
| WSL | 调用 `wsl.exe` | 不适用 | 移除平台分支 |

---

## 5. 逐项可行性分析

| 维度 | 现状 | 鸿蒙 7 侧能力 | 可行性 | 工作量 | 结论 |
| --- | --- | --- | --- | --- | --- |
| Rust 工具链 | Rust 1.89+，edition 2024 | Tier 2 含 Host Tools，std 预编译；`target_env = "ohos"` | 高 | 低 | 个别 libc ABI 差异需修（如 `timespec` 字段类型） |
| 窗口 / 事件 | winit 0.30 | 上游无鸿蒙后端；`tao` 已合并 | 中 | 中-高 | 需 fork/vendor winit 接入现成后端 |
| 画面呈现 | softbuffer 提交像素 | 无 softbuffer 后端；`OHNativeWindow` 可写缓冲 | 高 | 低-中 | 新增 `present/ohos`，直接请求缓冲并提交 |
| 输入法 | 自绘文本 + 完整 IME | ArkTS 输入法 + NAPI 桥 | 中 | 中-高 | 复用 CPUI 的 `TextEvent` 抽象，参照 Android 实现 |
| 剪贴板 | arboard | 系统剪贴板 NDK / ArkTS | 高 | 低 | 在 `platform/ohos` 内替换 |
| 文件选择 | 系统对话框 / 自绘 | Picker（ArkTS）+ 持久化授权 | 中 | 中 | 需 ArkTS ↔ Rust 桥接 |
| 文件系统 | `std::fs` POSIX 路径 | 沙箱 + 授权目录 | 中-高 | 中 | 需验证授权目录是否可按路径直接访问 |
| 字体 | swash 扫描系统字体 | 系统字体目录可能受限 | 中 | 低-中 | 优先系统字体，兜底内置字体（包体增大） |
| 拖放 | winit 拖放事件 | ArkUI 拖放事件 | 中 | 中 | 需桥接 |
| 无障碍 | accesskit_winit | 无 Rust 绑定 | 低 | 低 | 首版关闭 |
| 自动更新 | 三平台签名更新 | 不适用 | 低 | 低 | 走应用市场或手动安装 |
| 终端 | 本地 PTY | 禁止 fork/exec | 不可行 | - | 改为远程 SSH 终端或移除 |
| LSP / 格式化 | 外部进程 | 禁止 fork/exec | 不可行 | - | 首版关闭模块 |
| Git | git CLI | 无 CLI 可用 | 中 | 中-高 | 改 gitoxide，工作量集中在写操作与工作树 |
| 性能目标 | 95ms 冷启动等（macOS 数据） | 需真机复测 | 待验证 | - | 设为 P0 验收项 |

---

## 6. 关键硬点分析

### 6.1 窗口层：winit 无官方鸿蒙后端

- 事实：winit 上游鸿蒙支持 PR [#4330](https://github.com/rust-windowing/winit/pull/4330) 处于 closed 状态且未合并；`tao`（Tauri 使用的 winit 分支）鸿蒙 PR [#1128](https://github.com/tauri-apps/tao/pull/1128) 已于 2026-06 合并。
- 先例：Tauri 鸿蒙分支已在 HarmonyOS 7 PC 真机跑通（ArkTS 壳 + NAPI + 原生窗口）；SolidCraft 使用 `eframe-ohos` 适配层完成窗口、事件注入与输入法桥接。
- 方案：fork winit，将 `tao` 的 OHOS 后端移植进来，覆盖窗口创建、resize、DPI、鼠标、键盘、滚轮、触摸、IME 事件；保持 `winit` 公共 API 不变，减少 Winc 业务代码改动。
- 风险控制：diff 尽量小，长期推动上游或与 DEEIX 合作维护；升级 Winc 时只做 rebase。

### 6.2 进程沙箱：决定功能边界

- 官方 FAQ 明确：系统限制普通应用直接 Fork；手机产品不允许普通应用创建进程。PC 端虽无同等明确的公开条款，但社区实测与官方 IDE 问答均指向同样的管控（不要把 ELF 放在沙箱目录直接运行）。
- 影响：
  - 本地终端不可用；替代方案是远程 SSH 终端（russh + 远端 PTY）。
  - 外部 LSP / 格式化器不可用；Winc 自带不依赖 LSP 的跳转定义与查找用法，可保留基础编辑体验。
  - Git 必须内嵌；HTTP、更新、SSH 均需改为库实现。
- 需要实测确认：是否可以运行随 HAP 打包的、经过签名的 native 可执行文件；如可行可恢复部分工具链，但仍不应作为架构前提。

### 6.3 文件模型与输入法

- 文件：Winc 全栈按 POSIX 路径设计。鸿蒙 PC 可申请 Documents / Downloads 目录授权，并可通过 Picker 选择文件夹后 `persistPermission`（系统上限约 500 个 URI）。但任意路径（如用户自定义工程根目录、外接盘）不保证可读。
  - 需验证：授权目录内的文件能否被 `std::fs` 按路径直接打开、`mmap`、监听变化（inotify）以及进行目录遍历。
  - 兜底：增加"工作区授权"模型，工作区路径映射到授权 URI/FD；不完全支持时给出明确提示。
- 输入法：自绘编辑器的输入法接入是体验成败关键。CPUI 已有 Android 平台层（JNI + `InputConnection` + `TextEvent`），鸿蒙侧可按同一抽象实现：
  - ArkTS 侧用 `TextInput` 覆盖层或输入法框架承载键盘；
  - 通过 NAPI 将 commit / preedit / 删除 / 选区同步回 Rust；
  - Rust 侧上报光标矩形，用于候选窗定位。

---

## 7. 架构方案对比

### 方案 A（推荐）：ArkTS 薄壳 + Rust cdylib

```
ArkTS Ability (NativeAbility)
  ├─ 加载 Rust cdylib（NAPI）
  ├─ XComponent (SURFACE) → OHNativeWindow
  ├─ 输入法 / 文件 Picker / 剪贴板 / 权限（ArkTS 侧）
  └─ 事件与文本通过 NAPI 注入 Rust
Rust：Winc + CPUI
  ├─ winit (fork, OHOS 后端)
  ├─ cpui-render/present/ohos（CPU 帧提交）
  └─ cpui/platform/ohos（剪贴板、对话框、IME、字体）
```

优点：业务代码几乎不动，保留自绘 UI 与性能优势；可分期裁剪功能。
缺点：需维护 winit fork；NAPI 边界需要设计好线程与生命周期。

### 方案 B（不推荐）：ArkUI 重写界面

自绘 UI 资产全部作废；ArkUI 的声明式布局与文本模型不适合 GB 级文本编辑器；工作量与风险远高于方案 A。

---

## 8. 分期计划与工期估算

按 1–2 名熟悉 Rust 与鸿蒙 NDK 的工程师估算。

| 阶段 | 范围 | 工期 | 交付与验收 |
| --- | --- | --- | --- |
| P0 Spike | 交叉编译、HAP 壳、XComponent 出图、目录授权、单字符输入、进程限制实测 | 2–4 周 | 真机可启动、可编辑、帧时间与桌面版同量级；形成限制结论 |
| P1 MVP | winit OHOS 后端、打开文件夹、编辑、语法高亮、搜索、Markdown/图片预览、基础鼠标键盘 | 2–3 个月 | 可日常编辑单项目 |
| P2 完整度 | 完整 IME、剪贴板、拖放、文件对话框、Git 改 gitoxide、HTTP 改 reqwest | 3–4 个月 | Git 工作流闭环 |
| P3 取舍与增强 | 远程 SSH 终端、LSP/格式化替代、更新与无障碍 | 3–6 个月 | 明确"不支持清单" |

**总体：MVP 3–5 个月；接近全功能 9–12 个月。** 本地终端、外部 LSP、外部格式化无法等价恢复。

---

## 9. 风险登记表

| 编号 | 风险 | 可能性 | 影响 | 缓解措施 |
| --- | --- | --- | --- | --- |
| R1 | winit 鸿蒙后端不完整（多显示器、IME、拖放缺失） | 中 | 高 | 以 tao 实现为基线；P0 先验证核心输入输出 |
| R2 | IME 体验不达标（候选窗、预编辑、多光标） | 中 | 高 | 复用 Android 抽象；尽早做中文输入验收 |
| R3 | 授权目录无法满足项目读写 / 监听 | 中 | 高 | P0 实测；设计工作区授权模型与降级提示 |
| R4 | 进程限制导致终端 / LSP / 格式化不可用 | 高 | 中 | 首版裁剪；提供远程终端；明确功能边界 |
| R5 | Git 内嵌改造范围被低估 | 中 | 中 | 先做只读（状态、diff、日志），再补提交/推送 |
| R6 | 字体缺失或系统字体不可读 | 中 | 中 | 内置等宽与 CJK 字体；评估包体 |
| R7 | 性能目标无法达成 | 低-中 | 中 | P0 设定量化指标并真机测量 |
| R8 | 长期维护 fork 成本高 | 高 | 中 | 控制 diff；推动上游；与 DEEIX 协作 |
| R9 | 生态占比低、商业回报不足 | 中 | 高 | 立项前评估目标用户与分发策略 |
| R10 | GPL 合规与上架审核 | 中 | 中 | 分发即开源；准备源代码与许可声明 |

---

## 10. 决策点与验收指标

### 10.1 立项前需确认

1. 目标设备是否仅限鸿蒙 PC（2in1）？是否需要在手机 / 平板运行？
2. 分发方式：开发者侧载 / 企业分发 / 应用市场？
3. 功能取舍：本地终端、LSP、格式化是否可以"不支持"或"远程替代"？
4. 是否推动 winit 鸿蒙后端上游化，或与 DEEIX 联合维护？

### 10.2 P0 量化指标（建议）

| 指标 | 建议门槛 |
| --- | --- |
| 冷启动到首帧 | 不超过桌面基线 2 倍 |
| 打开 100 MB 文件内存占用 | 与桌面版同一量级 |
| 按键到画面更新 | 单帧内完成，主观无延迟 |
| 滚动每帧耗时 | 满足 60 fps（16.6 ms）预算 |
| 中文输入首字符延迟 | 无感知卡顿，候选窗位置正确 |
| 目录内文件读写 / 监听 | 授权目录内功能完整 |

---

## 11. P0 Spike 清单

1. 安装 Rust 工具链，确认目标可用：
   ```sh
   rustc --print target-list | grep ohos
   rustup target add aarch64-unknown-linux-ohos
   ```
2. 编译最小 cdylib，通过 NAPI 在 ArkTS 中加载并调用。
3. 创建 `XComponent(type: SURFACE)`，在 Native 侧获取 `OHNativeWindow`，请求缓冲区、写入纯色帧并提交，测量帧间隔。
4. 将鼠标、键盘、触摸事件从 ArkUI / XComponent 注入 Rust 事件循环（可先用日志验证）。
5. 申请 Documents / Downloads 目录权限，使用 Picker 选择文件夹并 `persistPermission`，验证：
   - `std::fs` 读写；
   - 目录遍历；
   - `mmap` 大文件；
   - 文件变化监听（inotify 或轮询兜底）。
6. 接入 ArkTS `TextInput` 覆盖层，验证英文与中文输入 commit / preedit / 删除。
7. 验证字体：系统字体目录可读性；不可读时加载内置字体。
8. 进程限制实测：尝试启动随包 ELF，记录失败信息与系统版本，形成结论。

---

## 12. 许可与合规

- Winc 为 **GPL-3.0-or-later**。分发移植版本需要提供对应源代码与许可声明；若仅内部使用，也建议保留合规记录。
- 鸿蒙应用需签名；上架应用市场需遵守华为审核规范。GPL 本身不构成上架障碍，但需确认应用市场对开源许可证的披露要求。
- 保留上游版权与 NOTICE；避免使用上游商标作为产品名（需与 DEEIX 确认品牌授权）。

---

## 附录 A：评估方法与证据

- 仓库源码：下载 `dev` 分支 tarball（约 6.1 MB），本地统计文件数、行数与引用次数；引用计数为文本匹配，用于量级判断，非精确 AST 统计。
- 平台能力：检索华为开发者文档、官方 FAQ、HarmonyOS 7 发布信息、Rust 官方 target 支持与社区移植记录。
- 先例：Tauri 鸿蒙分支真机记录、SolidCraft `eframe-ohos` 移植记录、Typst / edit 等纯 Rust 项目鸿蒙交叉编译记录。

## 附录 B：参考资料

1. Winc 仓库：https://github.com/luodenghua327/Winc
2. Winc 上游：https://github.com/DEEIX-AI/Winc
3. CPUI：https://github.com/DEEIX-AI/cpui
4. winit 鸿蒙 PR（未合并）：https://github.com/rust-windowing/winit/pull/4330
5. tao 鸿蒙 PR（已合并）：https://github.com/tauri-apps/tao/pull/1128
6. 在鸿蒙 PC 上用 Rust + Tauri 真机跑通：https://www.woshipm.com/share/6480497.html
7. SolidCraft 移植鸿蒙 PC 记录：https://blog.csdn.net/qq_41746324/article/details/169655164
8. Rust 鸿蒙交叉编译与 Tier 2 支持：https://blog.csdn.net/qq8864/article/details/161624297
9. 华为官方：应用 fork / 子进程限制：https://developer.huawei.com/consumer/cn/doc/harmonyOS-faqs/faqs-ability-112
10. 华为：授权持久化（persistPermission）：https://developer.huawei.com/consumer/cn/doc/HarmonyOS-Guides/file-persistpermission
11. 华为：文件夹选择与持久化（PC / 2in1）：https://developer.huawei.com/consumer/cn/doc/harmonyOS-faqs/faqs-local-file-manager-71
12. 华为：NativeWindow / XComponent 自定义渲染：https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/native-window-guidelines
13. HarmonyOS 7（API 26）发布信息：https://www.infoq.cn/article/uK4fMVxm5b7kRpyYSAGQ
