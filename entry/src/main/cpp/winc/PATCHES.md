# winc/ 依赖闭包 vendoring 记录（P1 T005；P2 上游同步至 v0.2.719）

本目录是 Winc 上游（`D:\MyApplication\Winc-dev\`，只读 git 克隆，checkout 在
`v0.2.719` = commit `814d888f`）P1 所需 crate 的副本，加 P0 已 vendor 的三件套
（winc-core / winc-emoji / winc-syntax，自 `entry/src/main/cpp/` 平移进来）。

**基线沿革**：初版 vendor（T005，2026-12-04）自上游 dev 分支 commit `5072ca4a`
（VERSION = 0.2.441，含 v0.2.441 tag 之后的「窗口置顶」等未发版功能）；P2
（2026-12-10）重 vendor 至 `v0.2.719`（`814d888f`），全部补丁经三方合并重放
（base = `5072ca4a`，ours = 初版补丁，theirs = v0.2.719）。**注意基线是 dev 分支
commit 而非 release tag**——用 tag 做 base 会把 tag→dev 间的上游演进误判为补丁。

## 来源与结构

- `crates/winc-{app,backend,config,editor,i18n,lsp,preview,search,typeset,vim,version,pty}`：
  复制自 `Winc-dev/crates/`（GPL-3.0-or-later）。**源码未改动**，改动只有各 crate 的
  `Cargo.toml`（见下）与源码 cfg 手术（T006，逐文件在本文件登记）。
- `crates/winc-{core,emoji,syntax}`：P0 M7 vendor 的副本平移自 `entry/src/main/cpp/`，
  Cargo.toml 保持 P0 的独立清单写法。
- `VERSION`：复制自 `Winc-dev/VERSION`；winc-version 的
  `include_str!("../../../VERSION")` 自本目录根解析。
- 未收录：`winc`（可执行入口，P1 由 winc-ohos cdylib 承担）、`winc-watch`、
  `winc-server`、`xtask`（构建工具）。

## Cargo.toml 改写（全部 12 个新收录 crate）

上游以 workspace 继承（`xxx.workspace = true`）组织依赖；这里改为独立清单（同 P0 M7）：

1. 去掉 `edition/rust-version/publish/license/repository/homepage/lints` 的 workspace
   继承，写明实际值；去掉 `[lints]`。
2. 依赖版本规格与 `Winc-dev/Cargo.toml` 的 `[workspace.dependencies]` 逐一相同；
   `winit` 与 `cpui-render` 改指本地 fork（`../../../winit`、`../../../cpui-render`）。
3. 去掉 dev-dependencies 与 `[[bin]]`（winc-pty；`src/main.rs` 保留但不构建），
   `winc-pty` 加显式 `[lib] path = "src/lib.rs"`。
4. winc-app 的目标依赖分组调整（ohos 裁剪）：
   - `all(unix, not(target_os = "macos"))` → `all(unix, not(any(target_os = "macos",
     target_env = "ohos")))`：zbus / wayland-* / x11-dl / png（X11 窗口图标）/
     arboard wayland-data-control 在 ohos 上不引入。
   - `not(target_os = "macos")` 组（arboard image-data、ed25519-dalek）**保留**在
     ohos：纯 Rust，剪贴板图片与更新签名校验可用。
5. winit 依赖规格：`{ path = "../../../winit", default-features = false,
   features = ["rwh_06"] }`——只开 raw-window-handle 0.6；ohos 后端不需要 x11/wayland。

## 源码 cfg 手术（T006，2026-12-05）

模式统一为 `all(unix, not(target_os = "macos"))` → `all(unix, not(any(target_os = "macos",
target_env = "ohos")))`（等价处逐一注明）。原则：只动编译所必需；子进程/环境变量类代码
（updates/shell_command/elevated/relaunch/askpass/instance/system::browser）保留原样，
运行期在 ohos 沙箱自然降级（execve 拒绝）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/lib.rs | `mod color_scheme/portal/trash/wayland/x11` 五个模块门控排除 ohos | 依赖 zbus/wayland-*/x11-dl（Cargo.toml 已排除） |
| winc-app/src/lib.rs | `run()` 中 color_scheme::watch 注册块排除 ohos | color_scheme 模块不在 |
| winc-app/src/lib.rs | `is_wayland()` 两个分支的门控改为含 ohos 排除（取反分支同步） | `winit::platform::wayland` 模块不存在（无 wayland feature） |
| winc-app/src/system.rs | `move_to_trash`：unix 分支排除 ohos，新增 ohos 分支返回 `Unsupported` | trash 模块不在；无回收站 |
| winc-app/src/system.rs | `reveal_in_file_manager` 的 show_items 后台块与 `show_items` 函数排除 ohos | zbus；ohos 落到 xdg-open spawn（运行期降级） |
| winc-app/src/app/lifecycle/appearance.rs | `system_theme` 两版本门控互换范围：非 linux-desktop（含 ohos）走 `window.theme()`（ohos 后端返回 None→深色），门户版本排除 ohos | color_scheme 不在 |
| winc-app/src/app/lifecycle/window.rs | `raise()` 的 wayland::activate 分支及其取反分支排除 ohos | wayland 模块不在；ohos 走 focus_window |
| winc-app/src/app/lifecycle.rs | `mod window_icon` 排除 ohos | X11 停靠栏图标解码用 png（Cargo.toml 已排除） |
| winc-app/src/app/lifecycle/events.rs | 建窗时 app_id/激活令牌/X11 图标块排除 ohos | startup_notify/wayland/x11 平台 trait 不存在 |
| winc-app/src/app/workspace/file_drop.rs | `drop_point()`：x11 查询排除 ohos，新增 ohos 分支绑定返回 `None` 的闭包 | x11-dl 不在；用最后指针位置 |
| winc-app/src/app/workspace/files.rs | `pick()` 的门户面板块排除 ohos | portal 不在；文件选择由 ArkTS picker 承担（US2/T015） |
| winc-app/src/credentials.rs | secret_service imp 排除 ohos；内存表 imp 的门控加入 `target_env = "ohos"` | zbus 不在；进程内表兜底（`available()` 为假） |

## P1 ohos 桥接（T014/T016 Rust 侧，2026-12-05）

系统文件面板由 ArkTS 侧承担（US2）。依赖方向：胶水层（winc-ohos cdylib）依赖 winc-app，
故请求槽与结果回投代理放在 winc-app 的顶层 `ohos` 模块，胶水层经 C ABI 读写（T015 补胶水
侧导出与 NAPI/ArkTS 编排）。结果经发起窗口自己的 `WindowProxy` 回投
`UserEvent::Picked/PickFailed`，下游 `on_picked`/`save_picked` 零改动。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/ohos.rs（新增） | 面板请求槽（`PICK_REQUEST` Mutex）、最近工作区兜底槽（`STARTUP_FOLDER`）、`PickPanel`（File/Folder/Save + C ABI 编码）、`put_pick_request`（**pub(crate)**，仅 files.rs 调用）/`take_pick_request`（pub）、`pick_result/pick_failed`（pub，经窗口代理回投）、`put/take_startup_folder`（pub）。`PickRequest` 的 `pick`/`proxy` 字段私有——胶水层只读 `panel`/`name` | 胶水层依赖本 crate，跨 crate 通道的最内层落点；公共面最小化：`proxy` 字段若 pub 会把 `WindowProxy`→`Envelope`→`UserEvent` 整链提升为公共可见（private_interfaces 连锁 8 条警告） |
| winc-app/src/app/workspace/files.rs | `pick()` 新增 `all(unix, target_env = "ohos")` 分支：`Pick`→`PickPanel` 映射（Open/BackgroundImage/KeyFile/OpenProject/Import*=File；SaveAs/SaveProject/ExportSettings=Save；目录类=Folder）后 `put_pick_request` 入槽 | T014：与 macOS/Linux/Windows 分支同级的 ohos 分支 |
| winc-app/src/app/workspace.rs | `mod files` 的可见性 `pub(super)` → `pub(crate)` | `crate::ohos` 需引用 `files::Pick`；纯可见性放宽，无行为变化 |
| winc-app/src/lib.rs | 新增 `#[cfg(target_env = "ohos")] pub mod ohos;`（pub：胶水层 winc-ohos 跨 crate 调用）；`run()` 在 `restored_folder` 判定后新增 ohos 兜底块：无命令行目标、无上次项目、无现场时消费 `take_startup_folder()` 打开侧栏（与命令行目录目标同一入口 `editor.open_folder`） | T016：dataPreferences 最近授权工作区的 Rust 消费端；有现场时现场优先，不消费兜底路径 |


未改动但已核对（ohos 上 `target_os = "linux"` 为真，以下均为子进程/环境变量/字符串类，
编译无碍、运行期自然降级）：`elevated.rs`（pkexec）、`shell_command.rs`（AppImage 探测）、
`relaunch.rs`、`instance.rs`（激活令牌环境变量）、`updates`（curl 子进程 + ed25519 纯 Rust）、
`selected.rs`/`clipboard.rs`（arboard x11rb 走 dl-libx11 dlopen，运行期连接失败即返回 None）、
`system/browser.rs`（xdg-open）、`app.rs`（cfg_attr only）。

## P1 ohos 字体兜底（T013 前置崩溃修复，2026-12-05）

上轮真机验证发现启动 2s 后确定性崩溃（SIGABRT×2）：`run()` 里
`cpui_render::FontSystem::new(&app::font_set(&config))` 在 ohos 上失败——cpui-render 的
fontconfig 桩恒报不可用，`Platform::Unix` 的固定候选（`/usr/share/fonts/...`）设备不存在
→ `Error::NoFont` → `eprintln!` 后 `std::process::exit(1)` → appspawn 拦截转 abort。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/app/lifecycle/appearance.rs | `font_set()` 新增 `#[cfg(target_env = "ohos")]` 兜底：未配置编辑区字体时注入 `FontSpec::Path("/system/fonts/NotoSansMono[wdth,wght].ttf")`；未配置界面字体时经新增 `ohos_ui_fonts()`（cfg ohos）注入 `HarmonyOS_Sans_SC.ttf` → `NotoSansCJK-Regular.ttc`（P0 真机验证过的路径，缺文件由渲染层跳过） | 设备无 fontconfig 且 Unix 固定候选不存在，显式路径兜底让 `FontSystem::new` 成功；仅 ohos 生效，其他平台零行为变化 |

预置的 ohos 行为决策（无源码改动）：`system_theme` 深色兜底、pick 无操作、trash Unsupported、
PRIMARY 选区写入运行期失败。

## P1 ohos 面板请求轮询/消费拆分（T017 前置真机 bug 修复，2026-12-05）

真机验证发现选择结果永远静默丢失：T014 的 `take_pick_request` 让胶水层轮询时**取走**了整个
请求（含 `pick` 与窗口代理），回投（`pick_result`/`pick_failed`）时槽已空直接 return——
ArkTS picker 正常返回，Rinux 侧无任何反应。改为「轮询只读、回投才消费」：

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/ohos.rs | `PickRequest` 增加 `polled` 标记；`take_pick_request` 重命名为 `poll_pick_request`（只读 `panel`/`name`，同一请求经 `polled` 只上报一次，不消费）；`pick_result`/`pick_failed` 内部经 `take()` 消费整个请求 | 轮询-回投两阶段共享同一请求：轮询阶段消费会丢掉回投所需的 `pick`/`proxy` |
| winc-ohos/src/lib.rs（自研胶水层，非 vendor） | `winc_ohos_take_pick_request` 改调 `poll_pick_request` | 对应上条改名 |

## P1 ohos 同目录重开恢复（T017 真机验证，2026-12-05）

授权失效降级（如 `bm uninstall -k` 清 grant 后启动）后文件树为空：`Workspace::open_later`
的根目录后台读取失败（EPERM）时根目录**不进缓存**，此后没有任何路径会再读它——`scan` 只挑
已缓存目录，重建行也只对要显示的目录补读。用户重新授权后以同一目录再次「打开文件夹」走
`switch_folder` 的 same-root 分支，原实现只 `show_files()`，树仍为空。修复（真机验证通过，
证据 docs/p1_t17_recovery_*.jpeg）：

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-editor/src/workspace/tree.rs | `Workspace` 新增 `pub fn want_root()`：把根目录重新排入 `missing.want` 后台读取队列 | 失败的根目录不在缓存里，需要显式重新排队；根目录已缓存时只是无害地后台重读 |
| winc-app/src/app/workspace/session.rs | `switch_folder` same-root 分支：`apply_project` 后新增 `ws.want_root()` + `restart_exited_watcher()` + `fetch_tree()`（原 `show_files()` 保留） | 重新授权后同目录重开时补上根目录的后台读取与树重建；`fetch_tree`（watch.rs）经 `take_missing`→`spawn_scan` 把读取交给后台线程，完成后经 `UserEvent::TreeScanned` 回到界面线程 |

## P1 外部删除提示（T021 真机验证修复，2026-12-05）

真机验证发现：打开的文件被外部删除（`rm`）且缓冲区有未保存修改时，界面无任何提示——上游
的删除提示在 `auto_save()`（files.rs）里，被 `config.auto_save != Off` 早退门控，默认
`AutoSave::Off` 下永不可达；`Document::check_disk_with(None)`（文件不存在）按「保留文档，
不当作修改」静默返回 `Unchanged`。缓冲区内容安全（Ctrl+S 会重新创建文件，无丢失），但缺少
任务要求的「明确提示」。修复（真机验证通过，证据 docs/p1_t21_deleted_notice*.jpeg）：

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/app/workspace/watch.rs | `poll_rereads` 的 `DiskBack::Checked` 分支：`metadata.is_none() && doc.is_dirty() && doc.deleted_on_disk()` 时经 `deleted_told.insert(id)` 去重后发 `NoticeKind::Warning`（消息与 `auto_save` 相同：`workspace-deleted-on-disk-key`/`workspace-deleted-on-disk`）；`metadata.is_some()` 时 `deleted_told.remove(&id)`（文件恢复后再次删除可重新提示） | 把删除提示从自动保存路径移到监视器磁盘核对路径：无论 auto_save 配置如何都提示一次；与 `auto_save` 共用 `deleted_told` 去重集合；`doc` 借用在 `self.notify` 前结束（NLL），无借用冲突 |

## P1.1 缺陷修复（2026-12-06）：鼠标滚轮一格 ≈ 3 行

真机验收后用户报告滚轮“一滚就飞”。根因：ArkUI 轴事件在鼠标滚轮下以角度上报，真机实测每格
45°（`OH_ArkUI_AxisEvent_GetScrollStep` 亦返回 45），而 C++ 桥（xcomp.cpp）原先把它当作
LineDelta 的“格数”直接下发；winc 在本移植的 ohos 分支上沿用 `WHEEL_NOTCH = 120`（1 个
LineDelta 格 = 120 逻辑像素），于是每格实际滚动 45 × 120 = 5400 像素。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/app/scroll/wheel.rs | `WHEEL_LINES` 的 cfg 增加 `target_env = "ohos"`；`WHEEL_NOTCH` 的 cfg 排除 ohos；`wheel_step()` 的“按行”分支与取反分支都加入 `target_env = "ohos"`，使 ohos 与 macOS 一样“一格 = 3 行” | C++ 桥已把 45° 归一化为 1 个 LineDelta 格（见 xcomp.cpp OnAxisEventCB）；此处按桌面编辑器取 3 行。仅 ohos 生效，其他平台零行为变化 |

注：方向与手势判定沿用上游逻辑；触摸（手指）滚动走 `inject_touch` 独立路径，不经本分支，行为不变。

## P2 键位附加表（2026-12-09）：IDEA 方案补 ctrl+p / ctrl+shift+v

真机诊断（物理键盘对照，hilog modifier 日志确证事件链正常）：IDEA 默认方案下
`ctrl+shift+n` 能正常弹出 QuickOpen（键位表分发正常），但 `ctrl+p` 无响应、
`ctrl+shift+v` 无响应。根因是**键位表缺行**，非事件链问题：
- OHOS 编译时 `Os::CURRENT = Os::Linux`（keymap.rs 的 `cfg!` 判定），取 pc 列；
  IDEA 表 pc 列 QuickOpen 仅 `ctrl+shift+n`/双击 Shift，`ctrl+p` 无绑定。
- IDEA 整表无 TogglePreview 行（仅 VS Code 方案有 pc 列 `ctrl+shift+v`）。
- P1-结论.md「Emacs 键位遮蔽」的诊断有误：Emacs ctrl+p/ctrl+e 只在 mac 列，
  OHOS 上不激活，不存在遮蔽；已在 docs/P2-进度.md 勘误。

注意 `rows_bindings` 的 `*_LINUX` 差异表按 `(action, when)` 只能**替换**主表已有行、
不能新增行，故 TogglePreview 补行走独立附加表 + `bindings()` 内拼接，不走 IDEA_LINUX。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/keymap/presets.rs | 新增 `#[cfg(target_env = "ohos")] const IDEA_OHOS` 附加表（`QuickOpen/Global/ctrl+p`、`TogglePreview/Editor/ctrl+shift+v`，IDEA_LINUX 表之后）；`Preset::bindings()` 在 `out.extend(own)` 后新增 ohos 门控块：`Preset::Idea` 时 `out.extend(rows_bindings(IDEA_OHOS, &[], os))` | 鸿蒙 PC（2in1 物理键盘）补桌面编辑器通行的两处绑定；附加行不参与 COMMON 的 taken 过滤（增强而非抢占）；仅 ohos 目标编译，mac/Windows/Linux 桌面行为零变化；与 COMMON 表 Terminal 上下文的 TerminalPaste `ctrl+shift+v` 无冲突（`When::Terminal` 与 `When::Editor` 上下文互斥） |

## P2 上游同步（2026-12-10）：5072ca4a（0.2.441）→ v0.2.719（814d888f）

上游同步流程：15 个 crate 源码整体替换为 v0.2.719；16 个带补丁源文件与 15 个
Cargo.toml 以三方合并重放（base = 5072ca4a 的 blob 内容，行尾统一 LF；merge-file
就地合并，冲突仅 lib.rs `restored_standalone` 与 presets.rs 上游排序改动两处，均已
按「双方保留/取上游」消解）。ohos.rs 为纯新增文件直接平移。

Cargo.toml 改写按原规则重放，上游版本间变化合并如下：

| crate | 上游 0.2.441→0.2.719 变化 | 处理 |
| --- | --- | --- |
| winc-app | `cpui-icons` 0.1→0.1.4；`sha2` 自 windows 目标组移入通用依赖（远端服务进程核对）；windows-sys 加 `Win32_System_Time` feature | 照搬；sha2 为纯 Rust，ohos 一并编译无害 |
| winc-preview | 新增 `encoding_rs`、`chardetng`（非 UTF-8 文本预览） | 照搬 |
| winc-syntax | 语法高亮引擎更换：自研 DFA 规则数据 → `limn-hl = "=0.7.0"`；`regex-automata` 改 `hybrid`+`syntax` features；删 `miniz_oxide` | 照搬（无本地补丁，源码随上游整体替换） |
| 其余 12 个 | 无变化 | 沿用初版改写清单 |

0.2.719 新代码引入的 ohos 不可用引用，按既有 cfg 手术模式门控（新增两条）：

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/app/workspace/session.rs | `focus_window_with` 的 wayland 激活令牌分支（`#[cfg]` 于 `if let Some(window)` 块）与 `activation_token_done` 方法：`all(unix, not(target_os = "macos"))` → 加 `target_env = "ohos"` 排除 | 引用 `crate::wayland`（ohos 上模块已排除）与 `winit::platform::startup_notify::WindowExtStartupNotify`（fork 未开 wayland feature，`request_activation_token` 不存在） |
| winc-app/src/app/lifecycle/events.rs | `WindowEvent::ActivationTokenDone` 分支同上排除 | 同上；且 fork 的 `WindowEvent` 无该变体 |

预置行为决策（无源码改动）：`focus_window_with` 在 ohos 上直达 `Request::Focus`，
无激活令牌申请；lib.rs `restored_standalone`（上游新行）与 ohos 启动兜底块共存。

## P2 第二批（2026-12-10）：OHOS 多窗口门控（隐患防护）

winc v0.2.719 的多窗口架构（进程层 `Winc { windows: Vec<Slot> }`）在 OHOS 上是隐患：
winit OHOS 后端为单隐式窗口（`create_window` 恒返回同一窗口，WindowId 恒 0），任何
追加窗口请求（菜单 NewWindow / OpenInNewWindow / MoveToNewWindow、最近列表
OpenRecentInNewWindow、会话恢复 `others`、标签拖出 `move_tabs_to_new_window`、
`editor.openFolderInNewWindow` 配置）触发 `Winc::new_window` 创建第二个 App 并
`event_loop.create_window` → 双渲染器争抢单 surface。上游请求汇聚点唯一
（`Winc::after_event` 全部经 `new_window`），单点门控即全覆盖；首窗口不经
`new_window`（lib.rs 直接 `reserve()`+`App::new()`），门控不影响启动。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/winc.rs | `new_window` 加 `#[cfg_attr(target_env = "ohos", allow(unreachable_code, unused_variables))]`；函数体在 folder 去重 raise 分支与 hidden 复用分支之后、`reserve()/App::new` 之前插入 `#[cfg(target_env = "ohos")]` 块：flash `cmd-one-off-no-new-window`（active 窗口存在时）+ `eprintln!` 后返回 `None` | OHOS 单 surface 上追加 OS 窗口必然导致双渲染器争抢；`MoveToNewWindow` 由 `after_event` 既有 `unwrap_or(from)` 回退把文档放回原窗口（不丢失），其余请求安全丢弃；保留前置的 folder 去重 raise（请求目录恰为现有窗口时复用提升，无新建）。ohos 早退使函数后半段不可达、参数/局部变量未用，cfg_attr 仅在 ohos 放宽这两个 lint。桌面平台零行为变化、lint 不变 |

## P2 第二批补丁 2（2026-12-10）：IDEA 方案分屏/窗格键位（真机 A1-A3 修复）

真机验证第二批分屏矩阵时 A1（`Ctrl+\` 右分屏）/A2（`Ctrl+K Ctrl+\` 下分屏）/A3
（`Ctrl+K Ctrl+←→` 窗格切换）全部无效，A4-A7（菜单/拖动路径）全部通过。排查结论：
事件链与键码映射均正常（xcomp.cpp 注入、winit OHOS keycodes.rs 2061→Backslash、
2014/2015→ArrowLeft/Right），失败纯在键位表——

1. 上游 IDEA 表（presets.rs `IDEA`）整表无 SplitRight/SplitDown/NextPane/
   PreviousPane 行，这些键只存在于 VS Code 表（上游 IntelliJ 同样不默认绑定分屏，
   桌面 IDEA 方案用户走菜单），因此 `Ctrl+\` 无任何绑定；
2. IDEA 表 `ShowCommit` 默认绑定 `ctrl+k`（Global 独立绑定），而键位查找
   （keymap.rs `lookup_allowed`）中同键位独立绑定严格优先于组合键前缀，`Ctrl+K`
   被直接消费为 ShowCommit，任何 `ctrl+k` 起头的组合键在 IDEA 方案下永远无法进入
   待定状态。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/keymap/presets.rs | `IDEA` 表上方新增 cfg 常量 `IDEA_SHOWCOMMIT_PC`（ohos 为 `&[]`，其余平台 `&["ctrl+k"]`），`IDEA` 表 ShowCommit 行 pc 列改用该常量 | ohos 上释放 `ctrl+k` 供组合键前缀使用；桌面平台编译产物不变（cfg 常量在 not(ohos) 下即上游原值） |
| winc-app/src/keymap/presets.rs | `IDEA_OHOS` 追加 4 行：SplitRight=`ctrl+\`、SplitDown=`ctrl+k ctrl+\`、NextPane=`ctrl+k ctrl+right`、PreviousPane=`ctrl+k ctrl+left`（均 Global、键位与 VS Code 表同款） | 键码映射已验证齐全，补齐绑定即生效；仅 ohos 目标编译。ShowCommit 在 ohos 失去默认键，仍可从菜单/命令面板执行（本移植无 commit 工作流依赖） |

## P2 第二批补丁 3（2026-12-10）：Markdown 文档中 ctrl+k 组合键被 MarkdownLink 挡住

补丁 2 上机后用户复测：A1-A3 全部通过，但「`Ctrl+K Ctrl+→` 切到 Markdown 文档的窗格
后再按 `Ctrl+K`」会在光标处插入 `[]()` 链接骨架（`winc-preview` paragraph::link 空选
区产物）。原因：IDEA 表首行 `MarkdownLink, Markdown, &["cmd+k"], &["ctrl+k"]` 是
when=Markdown 的独立绑定，同样优先于组合键前缀（keymap.rs `lookup_allowed`），在
.md 文档里 `ctrl+k` 被直接消费为插入链接；上游桌面 IDEA 方案行为一致（VS Code 方案
为此把 MarkdownLink 绑到 `ctrl+alt+k`）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/keymap/presets.rs | 新增 cfg 常量 `IDEA_MARKDOWNLINK_PC`（ohos 为 `&[]`，其余平台 `&["ctrl+k"]`），IDEA 表 MarkdownLink 行 pc 列改用该常量 | ohos 上 .md 上下文内 `ctrl+k` 也进组合键待定，分屏/窗格和弦在 Markdown 文档中行为一致；MarkdownLink 失去默认键，仍可从命令面板执行。桌面平台编译产物不变 |

## P2 第三批（2026-12-10）：ohos 启用滚轮平滑滚动（WheelGlide）

ohos 上鼠标滚轮/触控板每格 3 行直接跳变（「干涩」），而上游本就有滚轮过渡机制
（`WheelGlide`：每格 125ms 缓出、同向连续滚动累积续接），仅因 `next_wheel_glide()`
要求显示链接（display_link，macOS 14+/Windows 才有）被排除——上游注释：计时器绘制
平台帧与屏幕刷新不同步，「过渡只增加绘制量而不会更平滑」。ohos 触摸 Fling 惯性滚动
走同一 `next_frame` 计时器续帧路径（`animating()` 含 `wheel.glide`/`fling`，
`schedule_frame` 续帧，绘制前 `advance_wheel_glide`/`advance_fling` 推进），已被
真机验证流畅，故 ohos 不以显示链接为前置条件。逃生门：`editor.smoothScrolling`
配置设 `false` 可运行时关闭，无需回滚。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/app/scroll/wheel.rs | `next_wheel_glide()` 的 `follows_refresh` 改为互斥三分支 cfg：macOS/Windows 沿用 `display_link.is_some()`；ohos（`target_env = "ohos"`）恒 `true`；其余平台恒 `false`。同步更新函数文档注释 | ohos 计时器续帧路径已被触摸 Fling 验证，启用后滚轮每格 125ms 缓动、连续滚动累积，消除跳变；桌面平台（含 Linux）cfg 分支与原二进制等价 |

## P2 第四批（2026-12-10）：ohos 进程内终端后端（mksh 直连，无辅助进程）

ohos 沙箱禁止 execve 包内 ELF（SELinux W^X，已实测），`winc-pty` 辅助进程方案不可行
（探针证据 `docs/p2_term_mksh_probe.txt`）；系统 mksh 可 fork+exec，但 `/dev/ptmx`
EACCES 不可分配伪终端。方案：终端后端整体搬进 winc-pty 库内的一个线程（新增
`host/ohos.rs`），与主程序间用 `std::io::pipe()` 双向管道走原有分帧协议（完整复用
`host::client` 的收发线程）；shell 为 `/system/bin/sh -i` 子进程（pre_exec setsid
脱离进程组、stdout/stderr 同管道内核级合流），无回显——本地 `LineEdit` 行规程攒行、
回显、退格（宽字符按格宽）、Ctrl+C（扫 /proc 杀孙进程 SIGINT）、Ctrl+D（drop stdin）。
退出检测无 SIGCHLD：活 shell 每 [`EXIT_POLL`] 100ms `try_wait` 轮询 + 输出管道挂断。
环境变量照 helper 滤 TERM 系/补 HOME/PATH/LC_CTYPE/COLUMNS/LINES。帧调度逻辑与
`src/helper.rs` 保持一致（模块头注明需人工同步）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-pty/src/host/ohos.rs | 整文件新增（~1400 行，cfg `any(target_env = "ohos", all(test, unix))`）：`start_backend()` 起线程跑 `Backend` 事件循环（turn/poll/reap/spawn/finish），`Tab`/`Closing`/`LineEdit` 状态机 + 11 个单元测试 | ohos 无辅助进程可用，终端后端进程内化；`all(test, unix)` 让类 Unix 主机跑行规程单测（本机 Windows 不参与，真值靠真机矩阵） |
| winc-pty/src/host/client.rs | `Client::start()` 双 cfg 块：ohos 走 `super::ohos::start_backend()`（`Box<dyn Write/Read + Send>`，child 恒 `None`），非 ohos 保留原 `Command` 分支；`use std::process::Child` 提为无条件、`Command`/`Stdio` 门到 not(ohos)；读线程收尾 `if let Some(mut child)` | 收发线程/分帧/背压逻辑两端复用；非 ohos 编译产物与上游等价（cfg 分支二选一） |
| winc-pty/src/host.rs | 新增 `#[cfg(any(target_env = "ohos", all(test, unix)))] pub mod ohos;` | 模块声明门控，非 ohos 非 Unix-test 不编译 |
| winc-pty/src/lib.rs | 新增 `#[cfg(any(target_env = "ohos", all(test, unix)))] pub use host::ohos;` | 未 re-export 时 `host`（私有 mod）内 ohos.rs 的私有项在 linux `cargo test` 下全量 dead_code 告警 |
| winc-app/src/app/terminal/helper.rs | `start_terminal()`：ohos 分支 `path = PathBuf::new()` 占位（`Client::start` 忽略 program），非 ohos 保留 `helper_path()` 缺失降级（i18n `terminal-helper-missing`）；`helper_path()` 加 `#[cfg(not(target_env = "ohos"))]` | ohos 无辅助进程文件；桌面/辅助进程路径行为不变 |

## 测试批次（2026-12-10）：宿主回归测试套件（cfg(test) 门控）

按已批准计划（`.deveco/plans/1796889164205-shiny-circuit.md`）为 ohos 相关改动补宿主
单元测试；全部 `cfg(test)` 或 `any(target_env = "ohos", test)` 门控，设备构建与桌面
构建的二进制不变。宿主（Windows）运行：`cargo test -p winc-app --lib`（1002 通过）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/lib.rs | `pub mod ohos` 门控由 `target_env = "ohos"` 放宽为 `any(target_env = "ohos", test)` | 宿主 `cargo test` 编译 ohos.rs 的面板槽单测；非测试构建不变 |
| winc-app/src/ohos.rs | `pick_failed()` 按 `all(unix, not(target_os = "macos"))` cfg 分裂：门户平台原样回投 `UserEvent::PickFailed`，其余（宿主测试）只消费请求不回投；新增 `#[cfg(test)] mod tests`（`pick_slot_lifecycle`：空槽惰性/单次上报/回投消费/中毒恢复/槽复用 5 组用例 + `startup_folder_taken_once`） | `PickFailed` 是桌面门户平台变体（Linux/ohos 成立，Windows 宿主测试不存在），不能放宽变体门控（会破坏 Windows 下 UserEvent 匹配穷尽性）；测试钉住面板请求槽状态机（put/poll/result/failed/poison）与 T016 工作区兜底 |
| winc-app/src/winc.rs | `impl WindowProxy` 新增 `#[cfg(test)] pub(crate) fn for_test(EventLoopProxy<Envelope>)`（收件人固定 `Recipient::Active`） | 测试无法走 `Winc::run()` 正常构造路径；winit 每进程只允许一个事件循环（`RecreationAttempt`），测试内只建一次循环、代理克隆复用 |
| winc-app/src/keymap/presets.rs | `IDEA_OHOS` 门控由 `target_env = "ohos"` 放宽为 `any(target_env = "ohos", test)`；新增 `#[cfg(test)] mod tests`（`idea_ohos_bindings_parse`：六行全解析+键值断言；`idea_ohos_has_no_mac_bindings`：mac 列为空） | 直接断言表数据而非经 `Preset::bindings()`（其 ohos 附加分支保持 `target_env = "ohos"` 门控不动，不改变现有宿主测试行为）；钉住 P2 第二批键位（QuickOpen=Ctrl+P、TogglePreview=Ctrl+Shift+V、分屏/窗格） |

## P2 终端批次补丁（2026-12-10）：ONLCR 裸换行转换（无伪终端阶梯偏移修复）

真机终端矩阵 #1/#8：`echo`/`ls` 等多行输出呈阶梯状，每行缩进等于上一行输出长度。
根因：无 pty（`/dev/ptmx` EACCES，`docs/p2_term_mksh_probe.txt`），行规程不存在，
子进程输出裸 `\n`，光标换行不回列首。修复：`feed()` 入口做 ONLCR 转换
（裸 `\n` 前插 `\r`，`\r\n` 原样通过），状态机跨 chunk/unfed 边界持久。
宿主单测 `cargo test -p winc-pty --lib`：120 通过（含 2 个新 Onlcr 测试）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-pty/src/host/ohos.rs | 新增 `Onlcr` 状态机（`prev_cr` 标志，`\r` 后紧跟的 `\n` 放行）；`Tab` 新增 `onlcr: Onlcr` + `converted: Vec<u8>`（复用暂存）；`feed()` 签名改 `&mut Tab`，每段先经 `onlcr.push()` 转换进 `converted` 再喂 `term.feed()`，喂完清空；`feed_output()` 两处调用点同步；spawn 的 Tab 字面量补两字段；新增单测 `onlcr_inserts_cr_before_bare_lf`、`onlcr_keeps_crlf_across_chunk_boundaries` | 没有伪终端时模拟行规程 ONLCR；状态在 Tab 内持久，跨 `unfed`/`FEED_PIECE` 边界正确；`\r\n` 分段到达（`\r` 段尾、`\n` 下段头）不重复插 `\r`；桌面平台不编译（模块整体 cfg 门控不变） |

## P2 剪贴板批次（2026-12-11）：NDK pasteboard C API 直连（粘贴失效修复）

真机终端矩阵 #9：复制/粘贴全部失效。根因：winc-app 的 arboard 在 ohos 上走 Linux
X11/Wayland 后端，设备无 X11，`Clipboard::new()` 失败 → 读恒 `None`、写恒 false。
修复：文本读/写/HTML 读直连 NDK `libpasteboard`/`libudmf` C API（API 13+ 公共库，
`OH_Pasteboard_GetData`/`SetData` + udmf 组装）；图片/文件列表仍走 arboard（ohos 上
失败返回 None/空/false，行为不变，留待下批）。宿主单测 `cargo test -p winc-app
--lib`：1002 通过。读取管控（真机逆向 API 26 商业分支，服务端源码不公开）：无
`READ_PASTEBOARD` 的应用读剪贴板，剪贴板服务按"前台窗口近期收到真实纯 Ctrl+V
按键手势"放行（`IsCtrlVProcess`；编辑器纯 Ctrl+V 读取放行，真机证据
2026-12-11 03:24），`libpasteboard` 客户端缓存直供自写内容但会在前后台切换等场景
失效，失效后连自己写的内容也会被拒（status=201，证据 02:37 系列）。对策两层：
① `clipboard_ohos` 自写缓存（`GetChangeCount` 计数校验）兜底应用内粘贴；② 终端
粘贴额外绑纯 `ctrl+v`（presets.rs）让按键本身注册手势，跨应用粘贴随读取放行。
`READ_PASTEBOARD` 本身是 system_basic + ACL 受限权限（自动签名不含 acls，声明即
安装失败 `INSTALL_FAILED_GRANT_REQUEST_PERMISSIONS_FAILED`，实测 2026-12-11），
不依赖该权限。

| 文件 | 改动 | 原因 |
| --- | --- |
| winc-app/src/app/editor/clipboard_ohos.rs | 整文件新增（cfg `target_env = "ohos"`）：`unsafe extern "C"` 声明 libpasteboard/libudmf 两组 API；安全封装 `text()`/`html()`/`set_text()`——读经 `OH_Pasteboard_GetData` → `GetPrimaryPlainText`/`GetPrimaryHtml`，`IsRemoteData`（跨设备同步未完成，读取阻塞）时返回 `None`；写经 `UdmfData`+`UdmfRecord`+`UdsPlainText` 组装 → `SetData`；udmf 所有权约定：Uds 加入 Record、Record 加入 Data 后即销毁，GetData 的 Data 由调用方销毁；`set_text` 成功后取 `OH_Pasteboard_GetChangeCount`（全局变更计数）缓存自写文本（进程级 `Mutex<Option<OwnWrite>>`），读被服务端按权限拒绝（status=201，`libpasteboard` 客户端缓存未直供的场景）且计数未变（剪贴板仍是本应用写入的内容）时兜底返回缓存文本——真机证据：无 READ_PASTEBOARD 的应用读自己写的内容也会在客户端缓存失效（前后台切换等）后被服务端 `IsCtrlVProcess` 校验拒绝；计数拿不到（两端为 0）时仅写入后 15s 内兜底。读写结果经 `OH_LOG_Print`（`libhilog_ndk.z.so`，与 xcomp.cpp 同 domain 0x0057 / tag "winc.p1"）进 hilog 取证：Rust eprintln 不进 hilog，真机上 C API 成败只能靠日志判别 | arboard 在 ohos 不可用；NDK C API 是官方路径；跨设备数据与无权限按无内容降级，与 arboard 失败行为一致；自写缓存让应用内复制→粘贴不依赖服务端放行（真机权限管控的实测对策）；无 hilog 则每次真机失败都要盲猜是读失败还是写失败；桌面平台不编译 |
| winc-app/src/app/editor.rs | 新增 `#[cfg(target_env = "ohos")] pub(crate) mod clipboard_ohos;` | 模块声明门控 |
| winc-app/src/app/editor/clipboard.rs | `text()`/`html()`/`set_text()` 三方法 not(test) 臂分裂为 ohos（走 clipboard_ohos）与非 ohos（arboard 原路径）；`set_primary()` 加 ohos 臂（返回 false：PRIMARY 选区是 X11 特有概念，ohos 无此概念） | 最小接缝；图片/文件/PRIMARY 的 arboard 调用点不动（ohos 上失败降级不变）；桌面平台编译产物不变 |
| winc-app/src/keymap/presets.rs | 新增 cfg 常量 `TERMINAL_PASTE_LINUX`（ohos/测试为 `["ctrl+v", "ctrl+shift+v", "shift+insert"]`，其余 `["ctrl+shift+v", "shift+insert"]`），`COMMON_LINUX` 表 TerminalPaste 行 pc 列改用该常量；新增宿主单测 `terminal_paste_linux_ohos_includes_ctrl_v`（三键存在 + 全部可解析） | ohos 剪贴板服务只对"前台窗口近期收到真实纯 Ctrl+V 按键手势"的读取消权限校验（`IsCtrlVProcess`，真机证据 2026-12-11 03:24 放行 / 02:37 拒绝），`ctrl+shift+v` 不构成手势；绑纯 `ctrl+v` 让按键注册手势后读取放行，终端上下文中该 Terminal 作用域绑定使 Global 的编辑器 Paste 让位（`lookup_allowed` 的 `owned` 规则）。桌面 Linux 保持上游"单按 ctrl+v 留给终端里的程序"行为，编译产物不变 |

## P3 系统打开桥（2026-12-11）

xdg-open 在 ohos 不存在（spawn ENOENT，os error 2），54 处 open 调用点经
`system.rs` 的四个入口（open_url/open_with_default_app/open_in_browser/
reveal_in_file_manager）全部落空。改为「系统打开桥」：ohos 分支入队
（fire-and-forget，无回投），胶水层轮询交 ArkTS 分派（openLink /
startAbility viewData），真实成败由 ArkTS 侧 hilog + toast 承接。
入队即 `Ok`：调用点多为忽略返回值，语义变化可接受；桥契约见
cpp/render_bridge.h v9。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/ohos.rs | 新增系统打开桥队列：`OpenKind`（Url/File/Reveal + C ABI 编码）、`OPEN_QUEUE_CAP`（16，满丢最旧静默——模块宿主 test 也编译，不引 hilog 依赖）、`OPEN_REQUESTS: Mutex<VecDeque<(OpenKind, String)>>`、`put_open_request`（**pub(crate)**，仅 system.rs 调用）、`poll_open_request`（pub，胶水层消费）；单测 `open_queue_fifo_and_cap`（空队/FIFO/容量截断，单测试函数防静态队列并行干扰） | 与 pick 槽同层落点；VecDeque 队列而非单槽：链接可能连点；取出即消费（无结果回投，与 pick 槽的「轮询只读」语义不同） |
| winc-app/src/system.rs | 四个入口各插 `#[cfg(target_env = "ohos")]` 早退分支（`put_open_request` 后 `return Ok(())`；ensure_local/openable_url 校验保留在前），函数加 `#[cfg_attr(target_env = "ohos", allow(unreachable_code, unused_variables))]`；`reveal_in_file_manager` 文档注释补 ohos 路径说明 | xdg-open/D-Bus 在 ohos 均不存在；`#[cfg]` 块而非运行时 `cfg!()`：宿主非 test 构建无 `crate::ohos` 模块；cfg_attr 放行分支后的桌面死代码（winc.rs:1214 先例） |

## P3-D 文件监视取证（2026-12-11）：缺陷不复现，无代码改动

真机缺陷报障「应用打开的文件被其它应用修改后不同步/无重载提示」取证：TEMP 探针
（winc-app 监视链路四点 hilog，本批结束已整体移除，无残留）+ 真机分组测试。
**结论：全链路正常，缺陷不复现**——inotify（notify `RecommendedWatcher`）在
hmdfs（`/storage/Users`）上建立成功（`reliable=true`）且对跨应用写正常回事件：
终端自写（06:39:06 wake→take paths=1）、文件管理器跨应用新建（06:39:47/50）、
工作区已打开文档外部改写自动刷新（06:40:07/09，wake 在写入时刻而非获焦时刻，
排除 focus 检查掩盖）均通过，无需 PollWatcher 兜底。证据
`docs/tests/evidence/20261211-062500-p3-watch/`。

附带结论（无代码改动，供测试与文档参考）：
- Ctrl+O 在默认 IDEA 预设下无 OpenFile 绑定是**上游正确行为**（仅 VS Code 表有
  `ctrl+o`），打开文件走菜单「文件→打开…」或命令面板；非 ohos 缺陷。
- 独立文件（无工作区）本就不走 watcher：靠窗口获焦 `check_disk` 同步（P1 T021
  路径）；`extra_watchers` 只覆盖工作区附加目录与展开的符号链接。
- uinput 注入的组合键修饰键状态对 `GetKeyEventModifierKeyStates` 不可见
  （raw=0），被 xcomp.cpp 的 modifiers heal 误清——只影响测试注入，真键盘正常；
  设备场景脚本注入组合键（如 Ctrl+O）会失效，需用真键盘或单键注入。

## P4-A multiton Step 2（2026-12-12）：winc-app ohos 桥 per-slot 化（面板槽/兜底槽/打开队列按槽隔离）

P4-A 多实例批（每 OS 窗口 = 一个 UIAbility = 一套单窗口编辑器栈，winc.rs:1271
ohos 门控保持不动）Step 2 的 winc-app 侧：本文件（P1 新增）的全局单份状态改
`[MAX_SLOTS]`（8，与 xcomp.h `WINC_MAX_SLOTS`、winit-ohos `MAX_SLOTS`、
winc-ohos `MAX_SLOTS` 四处手工同步——winc-app 不能从 winit 导入：宿主测试时
winit 依赖编译无 cfg(test)，`platform::ohos` 不可达）。调用方分两侧：胶水侧
（winc-ohos，C ABI 线程）显式 `slot` 首参，app 侧（winc-app 槽位线程）按
thread-local 槽寻址（winc-ohos 派生线程时双注册 `winc_app::ohos::set_current_slot`
+ winit-ohos `set_current_slot`）。app 侧入口（`put_pick_request`/
`take_startup_folder`/`put_open_request`）签名不变——files.rs/system.rs/run()
零改动。宿主单测 `cargo test -p winc-app --lib`：1005 通过（+1
`per_slot_state_is_isolated`）。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/ohos.rs | `pub const MAX_SLOTS: usize = 8` + `valid_slot()`；thread_local `CURRENT_SLOT: Cell<u32>` + `set_current_slot(u32)->bool`（越界拒 false）/`pub fn current_slot()`；三个全局静态改数组：`PICK_REQUESTS: [Mutex<Option<PickRequest>>; 8]`、`STARTUP_FOLDERS: [Mutex<Option<PathBuf>>; 8]`、`OPEN_REQUESTS: [Mutex<VecDeque<(OpenKind, String)>>; 8]`（`[const { ... }; 8]` 初始化）；胶水侧五入口加 `slot: u32` 首参（`poll_pick_request`/`pick_result`/`pick_failed`/`put_startup_folder`/`poll_open_request`，越界静默 None/no-op）；app 侧三入口改按线程槽寻址（`app_slot()`）；测试适配（`locked(&PICK_REQUESTS[0])` 等）+ 新测 `per_slot_state_is_isolated`（槽 1 独占：线程槽范围门/打开队列跨侧收发/兜底槽/胶水侧越界静默；完整面板生命周期仍在槽 0 由 `pick_slot_lifecycle` 覆盖——winit 每进程一个事件循环，代理不可再建）；模块 doc 补「实例槽位」段 | 同进程多实例下各实例的面板请求/工作区兜底/系统打开队列互不串扰；MAX_SLOTS 本 crate 自带（宿主测试时 winit 依赖编译无 cfg(test)，其 `platform::ohos` 不可达，不能导入）；越界静默丢弃维持 extern "C" 边界不 panic 契约 |

## P4-A multiton Step 3（2026-12-12）：OpenKind 新窗口形态预留（kind=3）

Step 3 的 winc-app 侧改动极小：系统打开桥队列新形态 [`OpenKind::NewWindow`]
（C ABI 编码 3，render_bridge.h/ArkTS dispatchOpen 同步），通道复用既有
`put_open_request`（pub(crate)，调用方接入留后续批——菜单/拖出标签）。
ArkTS 分派：kind=3 → `context.startAbility`（multiton 新 UIAbility 实例），
target（新窗口工作区路径）经 want `parameters.workspace` 传入。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/ohos.rs | `OpenKind` 增 `NewWindow` 变体（`code()`=3，doc 注明 P4-A Step 3 入口预留）；`open_queue_fifo_and_cap` 测试补形态编码契约断言（0/1/2/3）+ NewWindow 队列往返 | 新窗口动作（winc.rs:1271 门控的 ohos 分支）需经既有打开桥出 ArkTS——新形态先落协议与通道，调用方（菜单/拖出标签）后续批接入时零协议改动；往返测试钉住 kind=3 不被队列路径变形 |

## P4-A multiton Step 3（2026-12-12）：ohos 关闭 hand_over 移交（双实例 SIGABRT 修复）

真机双实例 smoke（multiton launchType，两 UIAbility 共享进程 26390）实证崩溃：
第二实例链路 claimSlot slot=1 → register → surface created 全部正常，随后进程
signal 6（SIGABRT，appspawn `exit with signal:6`）。llvm-addr2line 符号化（对
`winc-ohos/target/aarch64-unknown-linux-ohos/release/libwinc_ohos.so`）：
`exit` ← `std::process::exit` ← `winc_app::run` ← `winc_ohos_start_app` 派生线程。
根因：`run()` 的 hand_over 块——ohos 无 CLI，`args` 恒空 → `new_instance`=
false → 第二实例 `hand_over` 走 unix 段 `forward_to_app`（instance.rs:495）连上
第一实例的 winc-instance socket 监听并移交成功，随后 `process::exit` 从线程杀
掉整个进程（两实例同灭，进程内任何 exit 都是全灭）。第一实例启动时无监听者 →
hand_over false → 正常。修复：`hand_over` 函数体首行 `cfg!(target_env = "ohos")`
早退 `false`（fork 既有 `cfg!` 控制流先例：winc-backend/remote.rs:1118）——P4-A
每实例各自运行完整编辑器栈，桌面单实例移交语义不适用。取 `#[cfg]` 整体裁块方案
的替代原因：调用点裁块会让 unix 移交链（`forward_to_app`/`forward_to`/共享侧
`deliver`/`encode` 系/`forwarded`）在 ohos 全量 dead_code 警告（14 条，基线 5
条）。`listen_for_launches` 保持不动（AppLock 获取失败时优雅 return；第一实例
仍绑 winc-instance 监听，on ohos 再无发送方，仅闲置）。宿主单测
`cargo test -p winc-app --lib`：1005 通过；ohos 目标检查回基线 5 条警告。
崩溃现场证据：`docs/tests/evidence/20261212-174500-p4a-multiton-impl-step3/`。

| 文件 | 改动 | 原因 |
| --- | --- | --- |
| winc-app/src/lib.rs | `hand_over` 函数体首行 `if cfg!(target_env = "ohos") { return false; }` + doc 注明 multiton 语义与崩溃实证；调用点保持原样 | ohos multiton 多实例共享进程：移交成功后的 `process::exit` 终止进程内全部实例（真机 SIGABRT）；第二实例经此路径必死（args 恒空 → 必走移交）。早退后第二实例跳过交接直接运行完整编辑器栈；`cfg!` 而非裁块：避免 unix 移交链 9 条新增 dead_code 警告 |




