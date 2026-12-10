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
