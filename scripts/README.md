# Winc-OHOS 回归测试套件

为 Winc → HarmonyOS 移植项目建立的三层回归测试能力（设计文档见批准计划；
历史依据见 `docs/P0-*.md`、`docs/P1-*.md`）：

| 层 | 位置 | 运行方式 | 设备依赖 |
|---|---|---|---|
| ① 宿主机静态门禁 | `check-static.ps1` + `tests/*.ps1` | PowerShell，零设备依赖 | 无 |
| ② Rust 宿主单元测试 | winc / winit fork 内 `#[cfg(test)]` 模块 | `cargo test`（Windows 宿主） | 无 |
| ③ 真机场景脚本 | `device/*.ps1` | PowerShell 驱动 hdc + uinput | arm64 真机 |

## 快速开始

```powershell
# 静态门禁（快速组：hygiene / patches-audit / cargo-check-forks）
.\scripts\check-static.ps1

# 全部门禁（追加 soname-check / timestamp-chain，后者跑一次完整构建）
.\scripts\check-static.ps1 -All

# 门禁 + fork 宿主单元测试（cargo test -p winc-app --lib 等）
.\scripts\check-static.ps1 -WithTests
```

## 第一层：静态门禁（`tests/`）

| 脚本 | 检查内容 | 失败拦截的历史问题 |
|---|---|---|
| `hygiene.ps1` | TEMP-DIAG 残留计数（warning）、`flexGrow` 禁用、`Winc-dev/` 只读纯净、根目录遗留物、ArkTS lint（Index.ets） | flexGrow 历史坑；Winc-dev 被污染 |
| `patches-audit.ps1` | 三个 fork（winc/winit/cpui-render）中 ohos 相关标记的文件必须已在各自 `PATCHES.md` 登记；winit 版本基线锁 0.30.13 | fork 补丁漂移、无登记改动 |
| `cargo-check-forks.ps1` | 三 fork `cargo check`（宿主）+ winit/winc-app aarch64-ohos 目标 check；`-WithTests` 追加宿主单元测试 | cfg(test) 放宽破坏设备构建 |
| `soname-check.ps1` | `libwinc_ohos.so` SONAME 存在、DT_NEEDED 无 Windows 路径、`libentry.so` 依赖裸 soname（构建后运行） | P0：lld 把 `D:\...` 嵌入 DT_NEEDED → 真机 dlopen 失败 |
| `timestamp-chain.ps1` | touch 任一 `winc-ohos/src/*.rs` 后完整构建，`.so`/HAP mtime 必须更新（构建后运行） | 陈旧 `.so` 静默打包 |

## 第二层：Rust 宿主单元测试

- **winc fork**：`cd entry/src/main/cpp/winc; cargo test -p winc-app --lib`
  — pick 单槽状态机、IDEA_OHOS 键位表（约 1002 个测试，含上游 winc 测试）。
- **winit fork**：`cd entry/src/main/cpp/winit; cargo test --lib`
  — OHOS 键码表 9 例 + 后端事件队列/IME 桥/并发 9 例 + 上游 5 例 = 23 个。
- 门控放宽均为 `any(..., test)` 纯增量，已登记 `winc/PATCHES.md`、`winit/PATCHES.md`；
  设备目标不受影响（aarch64 `cargo check` 双重验证）。

## 第三层：真机场景脚本（`device/`）

### 前置条件（务必先读）

1. **仅 arm64 真机**（MateBook）：x86_64 模拟器渲染本应用纯黑，脚本会直接拒绝。
2. 无线调试端口**每次会话变化**：设备上查看端口，`-Target <ip>:<port>` 传入
   （脚本内部 `hdc tconn`）。
3. hilog 采集统一 `-Q domainverifyoff` 流式落盘（域白名单会静默丢日志）。
4. uinput 修饰键状态**跨 `-K` 调用不保持**：组合键脚本内部已保证单次调用。
5. 坐标默认值来自 P1 真机证据（屏幕 ~3120x2080，编辑器中心 1560,1040）。
   **新设备首次运行需人工校准一次**：跑 `smoke.ps1` 后截图确认，再按需传
   `-ClickX/-ClickY` 等参数。
6. 半自动脚本（pick-lifecycle / truncation）会在控制台提示人工步骤，按提示操作。

### 脚本一览

| 脚本 | 自动化 | 断言要点 | 备注 |
|---|---|---|---|
| `smoke.ps1` | 全自动 | 构建→部署→截图非纯黑→hilog 含 `winc.p1`→零 faultlog 增量 | 历史上可拦截：模拟器黑屏、SONAME dlopen 失败、陈旧 .so、启动崩溃 |
| `ime-race.ps1` | 半自动 | 焦点切换×N 轮后无 attach-failed 洪泛、无 12800009 洪泛、零 faultlog | 编辑器截图落盘供人工比对字符丢失 |
| `stuck-modifier.ps1` | 全自动 | Ctrl 按住时焦点被抢后，Alt 探针读出的 g_modifiers 不含 CTRL 位 | **FAIL = 已知缺陷基线**（xcomp.cpp 修饰键自跟踪无复位逻辑），非新回归 |
| `resize-stress.ps1` | 全自动 | 窗口边缘拖拽×N 轮 + 重绘负载：零 AppFreeze/crash faultlog；present 失败计数落盘供趋势对比 | 边缘坐标需一次校准；探测原理：`presented N frames` 标记 |
| `pick-lifecycle.ps1` | 半自动 | A 双 Ctrl+O 只产出一次结果（单槽覆盖）；B 进程中途死亡后 relaunch pick 仍可用；C pickResult/pickFailed 配对统计 | 场景 B 需人工触发 Save As |
| `truncation.ps1` | 半自动 | **取证钉住现状**（无截断 pass/fail）：imeCommit/IME insertText 长度统计 | 人工经 IME 通道粘贴 >4KB 含 CJK 文本；硬件 Ctrl+V 不走该路径 |

### 用法示例

```powershell
# 冒烟（全自动，含构建与部署）
.\scripts\device\smoke.ps1 -Target 192.168.1.23:55555

# 已构建：跳过 build
.\scripts\device\smoke.ps1 -Target 192.168.1.23:55555 -SkipBuild

# IME 竞态 20 轮（app 已安装）
.\scripts\device\ime-race.ps1 -Target 192.168.1.23:55555 -Cycles 20

# 修饰键粘滞 3 轮探测
.\scripts\device\stuck-modifier.ps1 -Target 192.168.1.23:55555 -Cycles 3

# resize 压力（先校准边缘坐标）
.\scripts\device\resize-stress.ps1 -Target 192.168.1.23:55555 -Cycles 20 -EdgeX1 3116 -EdgeY1 1040

# pick 生命周期（含人工步骤提示）
.\scripts\device\pick-lifecycle.ps1 -Target 192.168.1.23:55555

# 静默截断取证（人工粘贴）
.\scripts\device\truncation.ps1 -Target 192.168.1.23:55555
```

## 证据约定

- 每次运行产出 `docs/tests/evidence/<yyyyMMdd-HHmmss>-<场景名>/`：
  - `meta.json` — 环境（宿主时间、设备、时钟偏移 ~1.8s、参数）
  - `result.json` — 逐条断言（pass/fail/warn/info + detail）
  - `hilog.txt` / 截图 / 各类统计 JSON — 原始证据
- **evidence 目录不入 git**（`.gitignore` 已排除）；整理后的结论应摘录进 `docs/`。
- 脚本退出码：0 = 全部断言通过；1 = 有 FAIL（`truncation.ps1` 仅在 faultlog 增量时非 0）。

## 已知缺陷基线（断言 FAIL ≠ 新回归）

| 场景 | 钉住的现状 | 修复立项另行处理 |
|---|---|---|
| `stuck-modifier.ps1` FAIL | 修饰键自跟踪无复位逻辑（`xcomp.cpp`） | 焦点被抢后 key-up 丢失 → Ctrl 永久粘住 |
| `truncation.ps1` 数据 | NAPI 边界 4×`char[4096]` 截断、CJK UTF-8 中间截断整段丢弃 | 后续按 `truncation-stats.json` 基线修复 |
| `hygiene.ps1` TEMP-DIAG warning | `xcomp.cpp` 5 处临时诊断日志（标注"验收后移除"） | `-Strict` 开关留待模拟器黑屏问题关闭后启用 |
