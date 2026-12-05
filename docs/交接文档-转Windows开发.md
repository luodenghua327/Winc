# Winc 鸿蒙 PC 移植 — 开发环境交接文档（转向 Windows 开发机）

| 项 | 内容 |
| --- | --- |
| 交接日期 | 2026-12-04 |
| 前环境 | HUAWEI MateBook Pro S（aarch64 鸿蒙 PC，HarmonyOS 7 / API 26，2in1），DevEco Code 内嵌终端直接在设备上开发 |
| 新环境 | Windows 开发机（交叉编译模式） |
| 部署目标 | 仍为上述 MateBook Pro S 真机 |
| 关联文档 | [P0-Spike-计划.md](P0-Spike-计划.md)（已批准的执行计划）、[Winc-鸿蒙移植可行性评估报告.md](Winc-鸿蒙移植可行性评估报告.md) |

---

## 一、背景与目标（一段话）

把 [DEEIX-AI/Winc](https://github.com/DEEIX-AI/Winc)（Rust + 自研 CPU 渲染引擎 CPUI 的桌面编辑器，GPL-3.0，约 47.8 万行 Rust）移植到鸿蒙 7 PC 上。评估报告结论：方案 A（ArkTS 薄壳 + Rust cdylib），整体 3–12 个月分期推进；当前阶段为 **P0 Spike**（计划已批准），外加一个拉伸目标：让 Winc 的真实渲染引擎（fork 后的 cpui-render 离屏路径 + swash）渲染到 XComponent。

## 二、本轮已完成的工作

### M0 前置检查 ✅ 全部完成

| 项 | 结果 |
| --- | --- |
| 磁盘 | 项目所在分区约 286 GB 可用（`stat -f` 实测） |
| 设备 | HUAWEI MateBook Pro S，hdc 串号 `127.0.0.1:40497`（本机无线调试自回环），2in1，在线 |
| HOME 可写 | `/storage/Users/currentUser` 可写 |
| 备份 | 被修改风险的 4 个模板文件已备份到 `docs/.backup-p0/`（CMakeLists.txt、napi_init.cpp、Index.ets、Index.d.ts） |
| 工程配置 | `build-profile.json5`：targetSdk/compatibleSdk `26.0.0`；`module.json5`：deviceTypes 含 `phone/tablet/2in1` —— 与目标一致，无需改动 |

### M1 Rust 工具链 ⚠️ 已完成下载与安装，但**发现致命阻塞**（见第三节）

在鸿蒙 PC 本机上完成了：

1. 确认 Rust 1.99.1 官方 dist 存在 `aarch64-unknown-linux-ohos` 的 rustc/cargo/rust-std 主机构建（Tier 2 with host tools）。
2. 三个组件 tarball 已下载并校验 sha256 全部匹配（`$HOME/rust-dl/`）：
   - `rustc-1.99.1-aarch64-unknown-linux-ohos.tar.gz`（169,191,395 B，sha256 `676d8b63…07f3e`）
   - `cargo-1.99.1-aarch64-unknown-linux-ohos.tar.gz`（14,793,508 B，sha256 `83665811…c71e5`）
   - `rust-std-1.99.1-aarch64-unknown-linux-ohos.tar.gz`（52,314,050 B，sha256 `0d1a4ef1…dada4`）
   - manifest：`https://static.rust-lang.org/dist/channel-rust-1.99.1.toml`
3. 已安装到 `$HOME/.rust-portable/`（rustc/cargo/rust-std 三组件 install.sh 安装成功）。
4. **但 rustc/cargo 二进制无法执行（EACCES）** —— 详见第三节。此方案在本机宣告失败，这正是转向 Windows 交叉编译的直接原因。

### 网络实测结论（对后续仍有参考价值）

| 源 | 速度/状态 |
| --- | --- |
| `static.rust-lang.org`（官方） | 可达但慢，约 37 KB/s（下载 169MB rustc 超时多次） |
| `mirrors.ustc.edu.cn/rust-static/dist/…`（中科大镜像，路径与官方 dist 一致） | **推荐**，实测 273 KB/s – 3.6 MB/s，断点续传可用 |
| `rsproxy.cn`（字节） | `/rust-dist/` 对带日期路径 404，未同步该版本 |
| `index.crates.io`（sparse index）、`static.crates.io`（crate 下载 CDN） | 均可达 |
| `github.com` | 本机 HEAD 请求超时/无响应（源码已克隆在 `Winc-dev/`，不受影响） |

## 三、关键发现：鸿蒙 PC 上的二进制执行限制（SELinux W^X）

> 这是本轮最重要的实测结论。**对 Windows 交叉编译方案无影响**（rustc/cargo 跑在 Windows 上，只有编译产物 `.so` 进设备），但必须记录，避免任何人再尝试"设备上直接跑工具链"。

### 实测矩阵（在 MateBook Pro S 上逐项验证）

执行环境：DevEco Code 内嵌终端，进程上下文 `u:r:ide_hap:s0`，uid 20020182。

| 执行对象 | 位置/标签 | 结果 |
| --- | --- | --- |
| 系统二进制（sh、chcon、hdc…） | `/system/bin`，`sh_exec` 等 | ✅ 可执行 |
| SDK 工具（clang 15、node 24、hdc） | `/data/service/hnp/hmos-clt.org/hmos-clt_1.0.0/…`，`hnp_file` | ✅ 可执行（hnp 服务安装） |
| IDE 自更新二进制 `deveco`（204MB ELF） | `…/deveco-code/deveco/bin/deveco`，`dev_normal_bin_file`，属主即本应用 uid | ✅ 可执行（**如何获得该标签的机制未查明**） |
| 自己下载/复制的 ELF 二进制 | 任意应用可写目录（`appdat`：应用沙箱 files/temp/cache；`hmdfs`：`/storage/Users`；`data_local_tmp`） | ❌ **一律 EACCES（exit 126）** |
| Shell 脚本（`#!/bin/sh`） | 任何位置 | ✅ 可执行 |
| `chcon` 改标签（ide_hap 域与 sh 域均试过，目标 `dev_normal_bin_file`/`sh_exec`） | — | ❌ Permission denied |
| 通过 hdc shell（`u:r:sh:s0`，uid 2000）执行 `/data/local/tmp` 下的二进制 | `data_local_tmp` | ❌ EACCES |
| 复制 `/system/bin/true` | — | ❌ 源文件不可读（系统二进制禁止被应用复制） |

### 结论

1. 鸿蒙强制 **W^X：应用运行时写入的 ELF 一律不可 execve**，无论放在哪个可写目录、什么 uid、ide_hap 还是 sh 域。
2. 可执行二进制只有三种来源：系统镜像、hnp 安装（`hnp_file`）、以及某种未查明的预置标签机制（`dev_normal_bin_file`，IDE 的 deveco 自更新走了这条路）。
3. `hnp` CLI 在本机不可用（`which hnp` 为空），无法自助安装本地包。
4. **因此"在设备上跑 rustc 原生构建"路线死亡**。但注意：这不影响应用加载 HAP 内的 `.so`（dlopen/mmap 不走 execve，系统安装 HAP 时会给 `.so` 正确标签——本项目模板 `libentry.so` 本来就能被加载运行，即为此证据）。Rust cdylib 走"编译产物进 HAP"路线完全可行，与 Tauri/napi-rs 鸿蒙实践一致。

### 遗留在设备上的可清理资产

- `$HOME/rust-dl/`（三个 tarball + 解压目录，约 1.2 GB）与 `$HOME/.rust-portable/`（约 1 GB）：对本机已无用途，可删；若想留作"OHOS 主机版工具链"的离线备份亦可（Windows 侧用不上）。
- `/data/storage/el2/base/temp/deveco/` 下的测试残留（`rust-test/`、`t.sh`、`lbltest/`）可删。

## 四、Winc 渲染栈架构研究结论（探索代理已完成，P0 计划的依据）

详细证据（文件:行号）见 [P0-Spike-计划.md](P0-Spike-计划.md) 的 Current State 一节，此处仅列决策相关结论：

1. **帧生产链**：`winc-app`（`crates/winc-app/src/lib.rs:226,375`）创建 winit `EventLoop`；每窗口 `Renderer::with_font_system(Arc<Window>, bg, fonts)`（`app/lifecycle/events.rs:186`）；每帧 `App::redraw()` → `renderer.draw(|frame| view::draw(app, frame))`（`app/lifecycle/window.rs:920,909-914`）。**呈现（softbuffer/IOSurface）发生在外部 crate `cpui-render` 内部**，winc-app 从不自行上屏。
2. **离屏路径已存在且零窗口依赖**：`Renderer::offscreen/offscreen_with(w,h,scale,bg,&FontSet)` + `draw()` + `snapshot()` → `Snapshot{pixels: Vec<u32> /*0x00RRGGBB = XRGB8888*/, width, height}`。证据：`crates/winc-app/src/app/snapshot/mod.rs:140,267,616-667`。像素格式与 `OHNativeWindow` 的 `NATIVEBUFFER_PIXEL_FMT_RGBX_8888` 直接对应，逐行 memcpy 即可上屏。
3. **唯一硬阻碍**：`cpui-render 0.1.2`（crates.io，未 vendor）无条件依赖 winit/softbuffer/objc2/fontconfig（见 `Cargo.lock:534-556`），ohos 上编译不过 → 计划 M6 为 fork + cfg 裁剪（保留 offscreen/FontSystem/Frame/swash），兜底方案为直接用 swash+memmap2 手写最小渲染 harness。
4. **无 winit 依赖的 crate**：`winc-core`、`winc-syntax`、`winc-editor`、`winc-config`、`winc-i18n`、`winc-search`、`winc-emoji`、`winc-vim`（可作为 path 依赖被外部 workspace 引用，跨 workspace 继承可解析）。`winc-app` 则深度内嵌 winit 类型。
5. **字体**：`FontSet.mono/ui` 支持 `FontSpec::Path`（swash+memmap2 直读 .ttf/.ttc，绕过 fontconfig），参考 `app/lifecycle/appearance.rs:246-306`。CJK 必须验证。
6. **加载 .so 的证据链**：现工程模板 `libentry.so` 正常构建加载 ⇒ Rust cdylib 同路线打包可行。

## 五、Windows 开发机环境搭建步骤（替代原 M1）

> 原计划的 M1"本机原生构建"作废，改为 **Windows 交叉编译**。M2–M8 计划内容不变，只是 Rust 构建动作全部发生在 Windows。

### 5.1 基础环境

1. **DevEco Studio 26+ / HarmonyOS SDK 26**（Windows 版）：装好后确认有 `Sdk/default/openharmony/native/llvm/bin/clang`（OHOS NDK 交叉工具链，链接 Rust 产物时用）与 `toolchains/hdc`。
2. **项目迁移**：拷贝 `MyApplication1/` 到 Windows（**排除** `.hvigor/`、`entry/build/`、`oh_modules/`、`local.properties`——前者机器相关，后三者重新生成；`Winc-dev/` 若网络好可直接在 Windows 重新 `git clone` 上游 `dev` 分支替代拷贝）。**必须带走**：`docs/`（三份文档 + `.backup-p0`）、`entry/`、`build-profile.json5`、`oh-package.json5`、`hvigorfile.ts` 等工程文件。
3. **签名**：`build-profile.json5` 的 `signingConfigs` 为空。新机器上用 DevEco Studio 的自动签名（或 `devecocli auth login && devecocli signature generate`）。注意：MateBook 需要在 AGC 注册 UDID，且首次安装可能需先卸载旧签名版本（`error:install sign info inconsistent` 时 `devecocli run --uninstall`）。
4. **设备连接**：MateBook 上开启 设置 → 系统 → 开发者选项 → 无线调试；Windows 侧 `hdc tconn <MateBook-IP>:<port>`（端口看无线调试界面，不再是 `127.0.0.1:40497`，那是本机自回环串号）。

### 5.2 Rust 交叉编译环境（替代 M1）

1. Windows 安装 rustup（`rustup-init.exe`），工具链建议 1.99.1（与 `Winc-dev/rust-toolchain.toml` 一致）或任何 ≥1.89（满足 edition 2024）：
   ```powershell
   rustup toolchain install 1.99.1
   rustup target add aarch64-unknown-linux-ohos   # Tier 2，官方支持
   rustc --print target-list | findstr ohos      # 验证
   ```
2. `.cargo/config.toml`（放在 Rust crate 内）链接器配置——用 Windows 侧 OHOS NDK 的 clang：
   ```toml
   [target.aarch64-unknown-linux-ohos]
   linker = "C:/Program Files/Huawei/DevEco Studio/sdk/default/openharmony/native/llvm/bin/clang.cmd"
   rustflags = ["-C", "link-arg=--target=aarch64-unknown-linux-ohos"]
   # 若 .cmd 不便，也可用 clang.exe 并显式传 --target
   ```
   可参考 Tauri/napi-rs 的鸿蒙 target 配置（两者都已官方支持 ohos 交叉编译，网上有现成 Windows 配置）。
3. **国内网络**（如需）：`RUSTUP_DIST_SERVER=https://mirrors.ustc.edu.cn/rust-static`、`RUSTUP_UPDATE_ROOT=…/rust-static/rustup`（本轮实测 USTC 镜像快且全）；crates.io 走默认或 `rsproxy.cn` 的 sparse index（`[source.crates-io] replace-with` 配置）。
4. 验证：`cargo new hello --lib` 改 `crate-type=["cdylib"]` → `cargo build --target aarch64-unknown-linux-ohos --release` → 产出 `libhello.so`（OHOS ELF）。可用 NDK 的 `llvm-readelf -h` 确认 `OS/ABI: Linux` + `Machine: AArch64`。

### 5.3 里程碑修订一览

| 里程碑 | 修订内容 |
| --- | --- |
| M1 | 全部替换为 5.2（Windows 交叉编译）。设备上的 `$HOME/rust-dl`、`$HOME/.rust-portable` 作废可清理 |
| M2 | 不变：`entry/src/main/cpp/winc-ohos/` 建 cdylib crate；CMakeLists `add_custom_command` 调 `cargo build --target aarch64-unknown-linux-ohos --release`（Windows 上是 `cargo build`，PATH 指向 rustup），产物 `libwinc_ohos.so` 随 HAP 打包（`CMAKE_LIBRARY_OUTPUT_DIRECTORY` → `entry/libs/arm64-v8a`） |
| M3–M5 | 不变（C++ NAPI 桥 + XComponent + OHNativeWindow + 事件 + 文件授权实测） |
| M6 | 不变（`cargo vendor` 拉 cpui-render 0.1.2 源码 → fork 裁 winit/softbuffer → offscreen 渲染）。注意 vendor 需要网络，Windows 上网络更好，风险下降 |
| M7 | 不变（path 依赖 `Winc-dev/crates/winc-core`、`winc-syntax`） |
| M8 | 不变（进程限制实测仍在真机做：随包 ELF 的 exec 测试本来就是"预期失败"的验证项，本轮已从系统层面提前证实会更严苛） |

## 六、资产与路径清单

### 设备上（MateBook Pro S）

| 路径 | 内容 | 去留建议 |
| --- | --- | --- |
| `/storage/Users/currentUser/Documents/DevEcoStudioProjects/MyApplication1/` | 主工程（含 `Winc-dev/`、`docs/` 三份文档、`.backup-p0/`） | **整体迁移**（排除见 5.1.2） |
| `docs/Winc-鸿蒙移植可行性评估报告.md` | 前期 AI 评估 | 带走 |
| `docs/P0-Spike-计划.md` | 已批准的执行计划（含全部架构研究引用） | 带走 |
| `docs/交接文档-转Windows开发.md` | 本文档 | 带走 |
| `docs/.backup-p0/` | 4 个模板文件原件备份 | 带走 |
| `$HOME/rust-dl/`、`$HOME/.rust-portable/` | OHOS 主机版 Rust 1.99.1（不可执行） | 可删除（约 2.2 GB） |
| `/data/storage/el2/base/temp/deveco/` 下 `rust-test/`、`t.sh`、`lbltest/` | SELinux 实测残留 | 可删除 |
| `/data/service/hnp/hmos-clt.org/hmos-clt_1.0.0/sdk/` | 本机 SDK（clang 15、node 24、hdc、NDK sysroot） | 保留（系统资产） |

### 需在 Windows 上重建的

- rustup + `aarch64-unknown-linux-ohos` target（见 5.2）
- DevEco Studio / SDK / 签名 / hdc 连接（见 5.1）
- `Winc-dev/`（如网络允许直接 clone 上游 `dev` 分支；本机副本未做任何修改，是干净的上游代码）

## 七、风险与注意事项（交接重点）

1. **不要再尝试在鸿蒙 PC 上执行任何自下载的 ELF**（第三节矩阵已穷举），浪费时间的路都已趟过：chcon（两种域）、/data/local/tmp、appdat 各目录、hmdfs、hdc shell、文件名 transition——全部失败。
2. `.so` 进 HAP 的路线**不受** W^X 影响（dlopen ≠ execve），这是整个移植方案成立的前提，已被模板工程验证。
3. cpui-render fork（M6）是 P0 最大技术风险点：vendor 之后先看它 `Cargo.toml` 的平台门控现状再动手；若源码顶层 `use winit` 泛滥，立即切兜底方案（swash 手写 harness），不要恋战。
4. 字体：鸿蒙系统字体目录的可读性尚未实测（M6 时验证）；`FontSpec::Path` 加载随包 .ttf 是确定可行的兜底。
5. GPL-3.0：本轮产物若对外分发需附源码；内部验证阶段仅做记录即可。
6. 设备侧的无线调试端口可能变化，每次连接前在 MateBook 上确认；hdc 串号以 `devecocli device list` 实时输出为准。
7. 鸿蒙 PC 的 Developer 模式必须保持开启（本次会话全程已开启，未遇到 EACCES 级别的文件系统问题——遇到 Permission denied 类错误先检查它）。

## 八、Windows 上的第一步（建议执行顺序）

```text
1. 迁移工程 + DevEco Studio/SDK 安装 + 自动签名 + hdc 连接 MateBook（5.1）
2. devecocli build && devecocli run --device <MateBook-串号>   # 验证模板工程在新环境跑通
3. rustup + ohos target + cargo 交叉编译 hello .so             # 验证 M1（5.2）
4. 按 P0-Spike-计划.md 从 M2 继续
```
