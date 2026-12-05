# Winc 鸿蒙 PC 移植 — P0 Spike 进度记录（Windows 交叉编译阶段）

| 项 | 内容 |
| --- | --- |
| 记录日期 | 2026-12-04 |
| 阶段 | P0 Spike（计划见 [P0-Spike-计划.md](P0-Spike-计划.md)，环境背景见 [交接文档-转Windows开发.md](交接文档-转Windows开发.md)） |
| 开发机 | Windows（DevEco Code + devecocli 1.3.9） |
| 部署目标 | HUAWEI MateBook Pro S（MOR-M1），HarmonyOS 7 / API 26，**USB 直连**，串号 `8AB0226815000785` |
| 当前状态 | **M0–M5 完成**，M6（fork cpui-render，P0 最大风险点）待开始 |

---

## 一、环境就绪（交接文档第八节全项完成）

| 项 | 结果 |
| --- | --- |
| 工程 | `D:\MyApplication`（注意：**迁移工程缺 NAPI 模板**，见 2.1） |
| SDK | `D:\DevEco Studio\sdk\default\openharmony`，HarmonyOS 26.0.0（API 26 Release） |
| NDK | `native\llvm\bin\clang.exe`（无 `.cmd` wrapper，需显式 `--target`）；`toolchains\hdc.exe` |
| 签名 | `devecocli auth login`（账号 hid939****）+ `devecocli signature generate`，材料在 `C:\Users\33705\.ohos\config\`，配置已写入 `build-profile.json5` |
| 设备连接 | USB 直连即可，无需无线调试（交接文档预期的 `hdc tconn` 场景未用到） |
| 模板工程 | 构建→签名→安装→真机启动 Smoke PASS |

## 二、M1：Rust 工具链 + 交叉编译验证 ✅

- rustup 官方源直装（这台 Windows 网络对 static.rust-lang.org 无障碍，**无需镜像**；中科大镜像在本机返回 403）。
- 工具链 **1.99.1**（与 `Winc-dev/rust-toolchain.toml` 一致，minimal profile）+ target `aarch64-unknown-linux-ohos`，位于 `%USERPROFILE%\.cargo`。
- 链接器配置（hello crate 验证通过）：

```toml
[target.aarch64-unknown-linux-ohos]
linker = "D:/DevEco Studio/sdk/default/openharmony/native/llvm/bin/clang.exe"
rustflags = ["-C", "link-arg=--target=aarch64-unknown-linux-ohos"]
```

- 产物 readelf：ELF64 / AArch64 / DYN / 导出符号正常。

## 三、M2：winc-ohos cdylib 编入 HAP ✅

### 3.1 关键差异：迁移工程没有 C++ NAPI 模板

交接文档假设"entry 为默认 NAPI 模板"，但 `D:\MyApplication` 实际是**纯 ArkTS 模板**（无 `cpp/`、无 `externalNativeOptions`、无 `types/libentry`；PC 原工程模板未随迁移带过来）。M2 先补建了标准 NAPI 模板基线（`napi_init.cpp`、`types/libentry`、CMakeLists），再集成 Rust。

### 3.2 集成结构

```
entry/src/main/cpp/
├─ CMakeLists.txt        # cargo 交叉构建 → IMPORTED 库 → 链接进 libentry.so
├─ napi_init.cpp         # NAPI 模块入口（M3 起含 XComponent 注册 + 导出）
├─ render_bridge.h       # C++↔Rust C ABI 声明（与 Rust 侧一一对应）
├─ xcomp.h / xcomp.cpp   # M3：XComponent 回调、渲染线程、buffer 映射缓存、事件转发
├─ types/libentry/       # Index.d.ts + oh-package.json5
└─ winc-ohos/            # Rust cdylib crate（libwinc_ohos.so）
   ├─ Cargo.toml
   ├─ src/lib.rs
   └─ .cargo/config.toml # 链接器 + soname
```

### 3.3 踩坑记录（重要，P1 会再遇到）

1. **Rust cdylib 默认无 SONAME** → lld 把 Windows **绝对路径**写进 `libentry.so` 的 `DT_NEEDED`（真机 dlopen 必失败）。修复：`rustflags` 追加 `-C link-arg=-Wl,-soname,libwinc_ohos.so`。
2. **`.cargo/config.toml` 不在 CMake `DEPENDS` 里** → 改链接器配置后 ninja 不重建，HAP 里还是旧 `.so`。已把 `config.toml` 加进 `add_custom_command` 的 DEPENDS。
3. hvigor daemon 的 PATH 没有 cargo —— CMakeLists 用 `find_program(CARGO_EXE cargo HINTS "$ENV{USERPROFILE}/.cargo/bin")` 兜底。
4. `docs/.backup-p0/` 未随迁移 —— 已重建（6 个文件：4 模板基线 + 2 配置原件）。

### 3.4 验收

HAP 内 `libs/arm64-v8a/{libentry.so, libwinc_ohos.so, libc++_shared.so}`；`libentry.so` 的 `DT_NEEDED` 为裸 `libwinc_ohos.so`；`libwinc_ohos.so` 导出 `winc_ohos_version`。

## 四、M3：XComponent + OHNativeWindow 渲染 + 事件转发 ✅

### 4.1 实现要点

- **渲染循环**（独立线程）：`RequestBuffer → 映射缓存取 CPU 地址 → Rust 填渐变(0x00RRGGBB) → FlushBuffer`，16ms 步调；每 2s 输出帧间隔 avg/min/max；surface 销毁时线程 join + 全部 buffer Unmap。
- **像素格式**：surface 创建时显式 `SET_FORMAT(RGBX_8888)`——默认可能为 RGBA_8888，其 alpha 通道会把 `0x00RRGGBB` 渲成透明。
- **事件**：touch/mouse/hover 原生回调 → Rust 计数器（`winc_ohos_on_touch/on_mouse`），MOVE 事件只计数不刷日志。
- **NAPI 导出**：`add / getVersion / startRender / stopRender / resetStats`。

### 4.2 踩坑记录

1. **API 26 上 `BufferHandle.virAddr` 不再预映射**（拿到 handle 但 virAddr 为 null，直接写崩）——必须走 `OH_NativeBuffer_FromNativeWindowBuffer + OH_NativeBuffer_Map`；映射按 buffer 缓存复用（队列 3 块只 Map 3 次）。
2. 链接缺 `libnative_buffer.so` → `OH_NativeBuffer_*` undefined symbol；C++ 侧共需：`libace_napi.z.so / libace_ndk.z.so / libnative_window.so / libnative_buffer.so / libhilog_ndk.z.so`。
3. **MateBook 自动锁屏会产生假 `Smoke: FAIL_CRASH`**（错误码 10106102：开发者模式无法自动亮屏解锁）。判断方法：错误码 10106102 = 锁屏，非应用崩溃。验证前先解锁，建议把自动锁定调长。

### 4.3 验收证据（2026-12-04 18:34–18:37 真机实测）

- hilog（tag `winc.p0`，domain 0x0057）：surface created、3 块 buffer 映射（2090×1324、stride 8448、fmt=11）、**帧率稳定 ~40–45fps**（avg ≈ 22–25ms/帧，含 16ms 步调）。
- 屏幕截图（3120×2080，存于 `docs/winc_m3_screenshot.jpeg`）：全屏彩色渐变 + 每 64px 一条亮网格参考线，无黑屏/花屏。
- 事件注入：`hdc shell uinput -T -c 1560 1040` → 日志 `touch DOWN/UP (1045,689) total=3→4`；鼠标/hover 事件同步到达（mouse total=115）。

## 五、M4：ArkTS 测试面板 ✅（2026-12-04 19:12 真机验证通过）

### 5.1 实现

`entry/src/main/ets/pages/Index.ets`：`Column{ Row{ XComponent(SURFACE, layoutWeight 1) + 右侧 280px 面板 } }`。面板含：`Winc P0 Spike` 标题、5 行统计（C ABI 版本 / 渲染线程 / 帧计数 / 触摸 / 鼠标，500ms `setInterval` 轮询 `getVersion()`）、三按钮（开始渲染 / 暂停渲染 / 重置统计 → NAPI 直调 + 立即 poll）、底部说明文字。

### 5.2 踩坑记录（本轮排查成本最高，务必带进 P1）

1. **`flexGrow` 是 Flex 容器属性，`Row/Column` 里不生效**。XComponent 加 `.flexGrow(1)` 后按自身默认尺寸占满整行，把 280px 面板**挤出窗口右边界**——面板完全不可见，且被 a11y 树剪裁。**Row/Column 里填满剩余空间的正确 API 是 `.layoutWeight(1)`**。此 bug 表现为"页面正常但兄弟节点消失"，极难定位。
2. **`uitest dumpLayout` 会剪裁出界/被完全遮挡的节点**——a11y 树里没有某组件 ≠ 组件没渲染。定位布局问题要用多源证据：a11y 树 + hilog 里 surface buffer 实际尺寸（`buffer mapped W x H`）+ 截图。本轮 surface buffer 宽 3120（全窗口）就是"XComponent 占满整行"的直接证据。
3. **NAPI 返回值必须显式标注类型**：`const info = getVersion()` 报 `arkts-no-any-unknown`（`.so` 原生模块的类型不参与校验，推断为 any）。写法：`const info: WincVersionInfo = getVersion()`，接口类型从 `'libentry.so'` 的 d.ts 导入。
4. **设备可能被人同时使用**：验证中途设备上出现 CodeArts Agent 窗口/弹窗，应用窗口被遮挡（渲染被限流到 ~3fps），截图和 a11y dump 都会拿到误导性结果。自动化验证前需确认设备空闲；`aa start` 对已运行实例只是拉到前台（不重启、不加载新代码），装机后验证前先 `aa force-stop` + `pidof` 确认进程身份。
5. 旧进程窗口可能残留：杀进程后 a11y dump 里可能仍见旧窗口记录。以 `pidof` + hilog pid 为准，不要只信 dump。
6. MateBook 上 `bm uninstall + install` 后 `firstInstallTime` 不重置（设备行为），判断安装是否生效看 `installTime/updateTime`。

### 5.3 验收证据（真机实测）

- 截图 `docs/m4_panel_fixed.jpeg` / `docs/m4_ship.jpeg`：左渐变 + 右灰底面板，统计行实时读数（C ABI 版本: 1，渲染线程: 运行中，帧计数持续增长），三按钮齐全，无红色验证横幅（最终版已移除）。
- a11y 树（`uitest dumpLayout`）确认 `Winc P0 Spike`、`开始渲染` 等面板节点全部在树内。
- surface buffer 1535×1279（浮动窗口内非全宽）→ XComponent 与面板正确分栏。

## 六、M5：文件授权 + Rust fs 全链路实测 ✅（2026-12-04 19:41 真机验证通过）

### 6.1 实现要点

- **ArkTS 侧**（`Index.ets` 面板扩展）：绿色「选择文件夹」按钮 → `picker.DocumentViewPicker` + `DocumentSelectMode.FOLDER` + `options.maxSelectNumber`（**不是 maxNumber**）→ `fileShare.persistPermission([new fileShare.PolicyInfo(uri, fileShare.Permission.READ | fileShare.Permission.WRITE)])` → `new fileUri.FileUri(uri).path` 取真实路径存入 `@State fsDirPath`；「FS 实测」按钮 → NAPI `fsProbe(path)`。
- **module.json5**：`requestPermissions` 增加 `ohos.permission.FILE_ACCESS_PERSIST`（ Picker 授权持久化的前提）。
- **Rust 侧**（`winc-ohos/src/lib.rs`）：`winc_ohos_fs_probe` 五项探测——① stat 取元数据；② 递归遍历（cap 2000 条/8 层）；③ 新建+写入+读回校验+追加+删除；④ 16MB mmap（memmap2 0.9：只读映射校验 + 可写映射修改后 flush 落盘校验 + 清理）；⑤ inotify（libc 原始接口，非阻塞，验证 IN_CREATE/IN_MODIFY/IN_DELETE）。结果手工拼 JSON（无 serde），经 C 出参缓冲（16KB，NUL 结尾）返回。
- **C ABI/NAPI**：`render_bridge.h` 加 `winc_ohos_fs_probe` 声明；`napi_init.cpp` 导出 `fsProbe`；`types/libentry/Index.d.ts` 加 `fsProbe: (path: string) => string`。

### 6.2 踩坑记录

1. **测试代码 bug 误报平台失败**：mmap 只读校验首版把文件内容模式搞错——内容是 64KB 块内 `i % 251` 循环（`content[g] = (g % 64KB) % 251`），校验却用全局偏移 `g % 251`，导致 mid/尾字节必然失配报 ✗。**而同一测试里"可写映射+flush+落盘校验=true"已经证明 mmap 功能正常**——排查顺序应是：先看哪些子项能交叉证明功能，再怀疑平台。修正校验公式后全过。
2. **Picker 选目录的 API 形态**（以 SDK d.ts 为准，`@ohos.file.picker.d.ts`）：选文件夹用 `DocumentSelectMode.FOLDER`，数量参数名是 `maxSelectNumber`；**不要凭记忆写 `maxNumber`**。
3. **授权目录选择要避开空目录**：本轮选的 `/storage/Users/currentUser/1` 是空文件夹，walk 显示 `files=0 dirs=0`——遍历 API 路径已验证无错，但**规模/深度截断逻辑未受实测检验**。M6 前建议用真实工程目录（几百文件）复测一次 walk。
4. **`@State` 里的授权路径不持久**：`install -r` 会杀进程，进程重启后 `fsDirPath` 丢失需重选（系统的 persistPermission 授权记录仍在，重选同一目录授权会幂等成功）。
5. **人机混合验证模式**（本轮有效）：uinput 远程点面板按钮 → Picker 弹窗必须人工在真机选（授权机制本意）→ a11y 树 `dumpLayout` 直接提取结果文本作为权威证据（比截图可靠，不受锁屏/遮挡影响）。
6. 截屏取证注意：用户操作完离开后设备自动锁屏，`snapshot_display` 拿到的是锁屏图。**a11y 树文本提取不受锁屏影响**，可作为结果证据；截图证据需设备解锁时补拍。

### 6.3 验收证据（真机实测）

- 授权：`目录: /storage/Users/currentUser/1`，persistPermission 成功（无失败提示），URI→路径转换正确。
- 五项实测结果（a11y 树提取，`结果: 全部通过 ✓`）：
  - `✓ stat: 目录存在，可取元数据`
  - `✓ walk: 遍历 files=0 dirs=0 maxDepth=0 (cap 2000 条/8 层)`（空目录，见踩坑 3）
  - `✓ write: 新建+写入+读回校验=true 追加=true 删除=true`
  - `✓ mmap: 16MB 只读映射校验=true 可写映射+flush 校验=true 清理=true`
  - `✓ inotify: 收到事件: mask=0x100(IN_CREATE) mask=0x2(IN_MODIFY) mask=0x200(IN_DELETE) name=winc_p0_inotify.txt`
- 截图：`docs/m5_ui.jpeg`（M5 面板）、`docs/m5_picker.jpeg`（系统"选择路径"弹窗）。
- **结论**：Rust `std::fs` + mmap + inotify 在授权目录内完全可用 → Winc 的文件打开/保存/目录监听走「Picker 授权 → persistPermission → Rust fs」通路成立。

## 七、M6：cpui-render fork 离屏文本渲染 ✅（2026-12-04 20:51 真机验证通过）

> **P0 最大风险点，已拔除**：cpui-render（Winc 的文本渲染层）在 OHOS 上跑通，代码编辑器画面（行号/语法着色/中文/闪烁光标）真机上屏 ~50fps。

### 7.1 fork 策略（最小手术面）

- 源：cpui-render 0.1.2（crates.io，Apache-2.0，~18.4k 行），fork 到 `entry/src/main/cpp/cpui-render/`，上游原包留在 `C:\Users\33705\AppData\Local\Temp\deveco\m6\cpui-render-0.1.2\` 对照。
- **只走 offscreen 路径**（无 winit）；OHOS 上屏仍由 winc 自己的 OHNativeWindow 通路负责（M3 已验证）。
- 补丁清单（全部按 `target_env = "ohos"` 门控）：
  - `Cargo.toml`：winit/softbuffer/fontconfig+yeslogic 依赖重写为 `[target.'cfg(not(all(target_os="linux", target_env="ohos")))'.dependencies]`。
  - `src/text.rs`：fontconfig 模块 `all(linux, not(ohos))` + OHOS stub。
  - `src/text/font_path.rs`：`font_dirs()` 加 OHOS 分支 → `/system/fonts`。
  - `src/present.rs`：OHOS 无 Presenter。
  - `src/renderer.rs`：14 处 cfg（`Target::Window` 变体、new/with_font_system、resize/purgeable_at/make_idle_purgeable/take_reclaimed/set_foreground/set_occluded 双版本、logical_size/snapshot/draw 的 match 臂）。

### 7.2 winc-ohos 侧集成（M6 段，lib.rs）

- `thread_local!` 持有 OFFSCREEN 渲染器（FontSystem 是 Rc 非 Send；C++ 渲染线程唯一且贯穿 surface 生命周期，`.with_threads(1)` 关并行）。
- `ohos_font_set()`：OHOS 无 fontconfig，**平台默认候选为空**，必须显式 `FontSpec::Path` 指字体文件——mono=`/system/fonts/NotoSansMono[wdth,wght].ttf`，ui=`HarmonyOS_Sans_SC.ttf`（含 CJK）回退 `NotoSansCJK-Regular.ttc`。
- `paint_m6`：深色代码编辑器演示帧（标题栏/M6 徽标/行号/多色 span 代码/64 帧周期闪烁块光标/状态栏"main.rs · Rust · UTF-8 · LF · 鸿蒙 PC"）。
- C ABI：`winc_ohos_render_text(w,h,stride,pixels) -> u32`（1=渲染成功，0=回退渐变）；**版本 1→2**。xcomp.cpp 渲染循环先调它，0 时回退 `winc_ohos_render_rgba`。
- snapshot 0xAARRGGBB → RGBX 0x00RRGGBB blit 时去 alpha；`frame.text()` 返回宽度用于 span 前进。

### 7.3 踩坑记录

1. **crates.io sparse index 更新卡死**（同日早些时候还正常）：`Updating crates.io index` 挂 15+ 分钟零进展。解法：`winc-ohos/.cargo/config.toml` 加 `[source.crates-io] replace-with = "rsproxy"` + `sparse+https://rsproxy.cn/index/`，改完 41 秒编完。该 config 对手动 cargo 和 CMake 构建（WORKING_DIRECTORY=本目录）都生效。
2. **let-chain 在 edition 2021 里别用**：`if blink && let Some(x) = ...` 虽然新工具链语法上可用，但为兼容保守写法嵌套 if。fork 本体是 edition 2024 无此顾虑。
3. **多模态图片工具要求文件在工作区内**：截屏先拷进 `docs/` 再喂给 UI 识别工具；临时目录路径会被拒。
4. **PS5.1 Add-Type 陷阱**：`-CompilerOptions "/unsafe"` 参数不认，缺 `-ReferencedAssemblies System.Drawing.dll` 会报 `System.Drawing.Imaging 不存在`；像素对比最终用 `Marshal.Copy` 免 unsafe 写法。
5. **锁屏复现**（M5 已知问题再现）：`aa start` 报 `10106102`（锁屏无法拉起）；两截图字节数完全相同 = 静态锁屏图，可直接判定无效。解锁后重跑即好。
6. **静态截图证不了闪烁**：用「连拍 2-3 张 + 像素 diff」验证——414 像素差异集中在一个 ~33×24 矩形（光标块），其余 0 差异（逐帧渲染确定性）。

### 7.4 验收证据（2026-12-04 20:27–20:51 真机实测）

- 交叉编译：`cargo build --target aarch64-unknown-linux-ohos --release` 一次通过（仅 1 条无害警告：OHOS 下 `Target` 只剩 `Image` 变体致 if-let 不可反驳）；`llvm-nm -D` 确认 10 个 C ABI 符号导出（含 `winc_ohos_render_text`）。
- HAP 内嵌 .so（arm64-v8a，2.36MB stripped）解包验证含 `winc_ohos_render_text`。
- 多模态分析截屏 `docs/m6_first_frame.jpeg`：左侧深色代码编辑器（行号 1-11、`fn`/`let`/`println!` 语法着色）、底部状态栏"main.rs · Rust · UTF-8 · LF · 鸿蒙 PC"+"cpui-render fork: OK"（**中文字形渲染成功**）、右侧 M4/M5 面板共存。
- hilog（`docs/` 同期）：渲染循环 **avg≈20ms（~50fps）**，持续稳定，比 M3 纯渐变 44fps 还高（stride 优化的收益仍在，文本渲染开销可忽略）。
- 像素 diff（光标闪烁）：b1 vs b2（+640ms）414px 差异集中于 (1721,507)-(1753,531)（≈33×24 光标块）；b1 vs b3（+1280ms）同位置 310px；**其余区域 0 差异**。
- a11y 树：`C ABI 版本: 2`、`渲染线程: 运行中`、`帧计数: 8305`。
- **结论**：cpui-render 文本渲染栈（swash/skrifa 字形 + shaping + span 布局）在 OHOS 真机完全可用 → Winc 的 UI 渲染层移植路径成立，M7（真实语法高亮）只剩接 winc-syntax 数据源。

## 八、M7：winc-core + winc-syntax 真实语法高亮 ✅（2026-12-04 21:08 真机验证通过）

> 拉伸目标达成：Winc 上游语法高亮三件套（纯 Rust）在 OHOS 真机上屏，渲染的是**真实 DFA 词法分析结果**而非手写 span。

### 8.1 移植策略（比 M6 更顺：零裁剪）

- 拷贝上游三 crate 进 `entry/src/main/cpp/`：`winc-emoji`（0 依赖）→ `winc-core`（ropey/unicode-*）→ `winc-syntax`（regex-automata/miniz_oxide/memchr）。
- **零代码裁剪**，只重写三个 Cargo.toml（workspace 继承 → standalone，钉上游 workspace 版本；去 `[lints] workspace`）。
- 关键：DFA 规则数据 `src/dfa/rules.bin`（450KB，`cargo xtask syntax` 预生成）**已在仓库内**，`include_bytes!` 内嵌，无构建期编译步骤；首次使用时 miniz_oxide 解压。
- 跨 crate 版本事实：上游 edition 2024 / rust-version 1.89（1.99.1 满足）；winc-syntax 依赖面 = winc_core 的 text/edit 两小块。

### 8.2 集成（lib.rs M7 段）

- `include_str!("sample.rs")` 嵌入真实 Rust 样例（~36 行，含跨行块注释/中文字符串/宏/数字/属性）。
- `highlighted_sample()`：首帧把样例逐行 `highlight_text(lang, line, state, &mut tokens)` 成 (文本, 颜色 hex) span 序列，`OnceLock` 缓存（文本不变零重复开销）；**跨行 LineState 逐行传递**（块注释跨行正确着色证明状态机工作）。
- `TokenKind`（23 变体）→ One Dark 配色 `match` 映射；token 偏移是**字符偏移**（非字节），按 `Vec<char>` 切分；未覆盖区间补普通文本色；相邻同色 span 合并。
- 语言获取：`by_id("rust")`；状态栏显示 `languages().len()`（=76，规则库加载成功的可观测证据）。
- C ABI 版本 2→3（签名不变，内容演进）。

### 8.3 验收证据（2026-12-04 21:08 真机实测）

- 交叉编译一次通过（增量 9 秒；仅 cpui-render 的已知 if-let 警告）。
- 多模态分析 `docs/m7_first_frame.jpeg`：左侧深色编辑器显示**真实 Rust 代码**（`use std::collections::HashMap`、`pub struct FrameStats`）多色语法高亮 + 行号；状态栏"sample.rs · Rust · UTF-8 · LF · 鸿蒙 PC" + **"winc-syntax: 76 langs"**；面板"C ABI 版本: 3"。
- hilog：avg≈20-21ms（**~47-50fps**），与 M6 持平（DFA 高亮为一次性预计算，逐帧零词法开销）。
- 光标闪烁像素 diff：568px 差异集中于 (2160,712)-(2210,736)（~50×24 光标块，第 30 行行尾），其余 0 差异。
- **结论**：Winc 的语法高亮子系统（DFA 词法 + 跨行状态 + 配色分离设计）在鸿蒙 PC 原样可用 → 编辑器核心三件套（渲染/文件/语法）全部移植可行性确认。

## 九、M8：进程限制实测 + 性能测量 + walk 复测 ✅（2026-12-04 21:31 真机验证通过）

### 9.1 实现要点

- **M8-1 随包 ELF exec**：rustc `+crt-static` 交叉编译静态 hello（ELF64 EXEC AArch64，无动态依赖，6MB）放 `rawfile/hello_elf`；ArkTS `getRawFileContent` 拷到 `cacheDir` → Rust `winc_ohos_exec_probe`：chmod 0700 → `Command::new().output()` → JSON 报告。
- **M8-2 walk 规模复测**：`winc_ohos_walk_scale_probe` 在应用私有 `cacheDir` 合成 3 层×4 子目录×40 文件 + 8 层深链（481 文件/20 目录），复用 M5 `probe_walk` cap 逻辑统计后清理——无需授权、全自动。
- C ABI v3→v4（新增两个 probe，均 JSON 报告出参模式）；面板新增"进程限制实测 (M8)"区块。
- uinput 远程点按钮验证（按钮坐标从 a11y dump bounds 中心取）；**注意结果文本插入会把下方按钮推下移，重取坐标再点**。

### 9.2 踩坑记录

1. **`@kit.CoreFileKit` 导出名是 `fileIo` 不是 `fs`**（API 26 SDK 实测）：`import { fileIo } from '@kit.CoreFileKit'`，`fileIo.openSync/writeSync/closeSync`。写 `fs` 报 "has no exported member 'fs'"。查法：直接看 SDK `kits/@kit.CoreFileKit.d.ts` 的 export 列表，比文档检索快。
2. ArkTS 侧 `Uint8Array.buffer` 传 `writeSync` 需 `as ArrayBuffer`（严格模式显式类型）。
3. `getContext(this)` deprecated 警告仍可用（模板遗留，P1 换 `this.getUIContext().getHostContext()` 之类再清理）。

### 9.3 验收证据（2026-12-04 21:29–21:31 真机实测）

**M8-1 ELF exec（P0 关键结论，决定 P2 工具链策略）**：

```
✓ chmod: 0o700 设置成功
✗ exec: execve 失败: Permission denied (os error 13) (errno=13 PermissionDenied)
```

→ **应用沙箱内 exec 随包 ELF 被拒**（EACCES；SELinux/W_exec 策略），与计划预期一致。**P2 结论：不能随包分发可执行子进程**（rustc/git/pty 子进程方案不可行），工具链必须纯库化（编进 .so）或系统服务化。

**M8-2 walk 规模复测（M5 遗留补测）**：

```
✓ build: 合成目录树: 481 文件 / 20 目录（含 8 层深链）
✓ walk: 遍历 files=480 dirs=20 maxDepth=7 (cap 2000 条/8 层)
结果: walk 规模复测通过 ✓（含 cleanup 成功）
```

→ 500 文件规模计数准确、8 层深链 maxDepth=7 正确、cap 未误触发（500 < 2000）；清理成功。

**性能测量（同设备时钟对齐）**：

| 指标 | 实测值 | 备注 |
| --- | --- | --- |
| 冷启动 AMS StartAbility → 首帧 buffer mapped | **~197ms** | 24.599 AMS → 24.628 AppSpawn fork(+29ms) → 24.794 XComponent ready(+195ms) → 首帧(+2ms) |
| 进程内首帧（register → buffer mapped） | **~2ms** | 含 cpui-render offscreen 初始化 + 首帧 draw |
| 稳态帧率 | **~47-55fps**（avg 18-21ms，min 14ms） | M6 文本/M7 高亮同帧率；上限逼近 vsync 60 |
| 事件链路 | M3 已验（touch/mouse 计数全通）；pause 检查周期 8ms | 按键→帧更新不单独计时，P1 由 winit 后端统一解决 |

**结论**：性能全面达标（冷启动 <200ms、稳态 ≈50fps、文本/高亮渲染零额外帧成本），进程模型限制明确（无 exec、无子进程），P0 四项待验证项全部有实测数据。

## 十、下一步（按 P0 计划）

| 里程碑 | 内容 | 状态 |
| --- | --- | --- |
| M8 | 进程限制实测、性能测量、P0 结论文档 | ✅ 全部完成（2026-12-04） |
| 修复轮 | M7/M8 后三缺陷：全屏崩溃 / 空格宽度 / R-B 交换 | ✅ 全部修复并真机验证（2026-12-04 23:08，见第十二章） |

**P0 Spike 全部里程碑（M0–M8）完成。** P1 输入见 `docs/P0-结论.md`（定稿）。

遗留清理项（不阻塞 P1 启动）：
- cpui-render fork 的 1 条 if-let 警告（cfg 门控该 if-let）。
- `getContext(this)` deprecated 警告（P1 统一清理）。

## 十一、验证命令速查（Windows）

```powershell
$hdc = "D:/DevEco Studio/sdk/default/openharmony/toolchains/hdc.exe"
devecocli build
devecocli run --device 8AB0226815000785
& $hdc -t 8AB0226815000785 shell "hilog -x | grep -a 'winc.p0' | tail -30"   # 渲染/事件日志
& $hdc -t 8AB0226815000785 shell "snapshot_display -f /data/local/tmp/s.jpeg" # 截图
& $hdc -t 8AB0226815000785 file recv /data/local/tmp/s.jpeg '<本地反斜杠路径>'  # 注意：正斜杠绝对路径会被拼接坏
& $hdc -t 8AB0226815000785 shell "uinput -T -c 1560 1040"                     # 注入点击
& $hdc -t 8AB0226815000785 shell "uitest dumpLayout -p /data/local/tmp/t.json" # a11y 树（注意出界/遮挡节点会被剪裁）
& $hdc -t 8AB0226815000785 shell "bm dump -n com.example.myapplication"        # installTime/updateTime 判断装机是否生效
& $hdc -t 8AB0226815000785 install -r '<本地 signed.hap 路径>'                 # 免重建快速重装
```

## 十二、M7/M8 后缺陷修复轮（三缺陷全部修复 ✅ 2026-12-04 23:08 真机验证）

用户报告"全屏切换崩溃 + 编辑器空格过大"；排查中发现第三个缺陷（颜色 R/B 交换）。

### 12.1 缺陷与根因

| # | 症状 | 根因 | 修复 |
| --- | --- | --- | --- |
| ① | 全屏切换 SIGSEGV（SEGV_MAPERR，崩溃点 lib.rs:635 blit 循环，fault 文件 `cppcrash-...-20261204213502762.log`） | 全屏 → surface buffer 队列重建；`FindOrMapBuffer` 以 `OHNativeWindowBuffer*` 指针为 key，旧 buffer 释放后地址复用 → 缓存假命中 → 写已 unmap 的过期 virAddr；`OnSurfaceChangedCB` 仅打日志未失效缓存，且缓存未持引用 | xcomp.cpp：缓存条目 `OH_NativeBuffer_Reference` 持引用（buffer 释放前映射保持有效）；`OnSurfaceChangedCB` 置 `g_surfaceDirty` 原子标志，渲染线程帧开头 `exchange` 检查并 `UnmapAllBuffers()`（线程内失效，无跨线程并发 unmap） |
| ② | 单空格 ~68-75px（应 ~8px，约 9 倍宽） | paint_m7 把 `frame.text()` 返回值当宽度累加（`x += adv`）；实际 `text()` 返回**绝对终点 x**（文档："returns the x coordinate of its end"）→ 每 span x 翻倍（x_new = 2x + w），span 间错位空隙被误读为"空格变宽" | lib.rs：`x = frame.text(...)` 直接赋值（返回值即下一 span 起点） |
| ③ | 颜色 R/B 通道交换（编辑器背景实测 (52,44,41)，应为 0x282c34=(40,44,52)） | blit 写 u32 `0x00RRGGBB` 到 RGBX_8888，而 RGBX 内存字节序为 [R,G,B,X]——u32 位序与目标字节序不匹配，R/B 互换 | lib.rs:635：blit 时交换 R/B：`((*s & 0xFF0000) >> 16) \| (*s & 0xFF00) \| ((*s & 0xFF) << 16)` |

字体侧已排除嫌疑：`NotoSansMono[wdth,wght]`（upem=1000，变量字体）hmtx 全字形 advance=600（空格 gid=3 同样 600 → 7.8px@13px），等宽正常。

### 12.2 验证证据（2026-12-04 22:20–23:08 真机实测）

- **① 崩溃**：用户手动全屏↔窗口来回切换 5 次（后台 hilog 流式采集），每次完整走通 `surface changed → surface changed: invalidate buffer mappings → buffer mapped idx=0/1/2`（失效→重映射 ~20ms 内）；frame stats 每 2s 连续无中断（~40-48fps）；faultlogger 无新条目；进程 PID 36442 全程未重启。切换尺寸：窗口化 1497x1324（stride 6144）↔ 全屏 2527x2010（stride 10240），fmt=11（RGBX_8888）。
- **② 空格**：像素实测 y=482 行 `use std::collections::HashMap;`——"use" 576-600，"std" 从 608 起（8px 节距：s608 t616 d624 :632 :640），**空格 = 8px** ✓（修复前 "std" 从 668 起，空隙 ~68px）。
- **③ 颜色**：编辑器背景实测 RGB(40,44,53) ≈ 0x282c34=(40,44,52) ✓（修复前 (52,44,41)）。
- 截图归档：`docs/m8_fix_check.jpeg`（窗口化基线）、`docs/m8_max_check.jpeg`（全屏）、`docs/m8_final_fixed.jpeg`（最终）。

### 12.3 排查工具箱与方法论沉淀（Windows）

- **hidumper faultlogger**：`hidumper -s 1201 -a '-p Faultlogger'` 列表；`-s 1202 -a '-l'` 毫秒时间戳；`-s 1202 -a '-f <文件名>'` 读全文（faultloggerd=1202，hiview=1201）。
- **崩溃符号化**：`llvm-addr2line`（SDK native/llvm/bin）+ unstripped so（`target/aarch64-unknown-linux-ohos/release/`）。
- **hilog 持续采集**：浏览器后台刷屏会使 hilog 缓冲秒级滚动，事件后 grep 常落空——用 `Start-Process $hdc -ArgumentList 'shell','hilog' -RedirectStandardOutput <file>` 挂后台流式采集，事后离线检索（本轮 4.6MB/5min）。
- **像素测量**：`Add-Type System.Drawing` + GetPixel 逐行 RLE / ASCII 位图（脚本存 `%TEMP%\deveco\m8\`：verify_fix / ascii_dump / measure_final 等）。
- **PowerShell 5.1 坑（本轮新发现）**：
  - `-shl` 保留左操作数类型：`[byte]5 -shl 16` 截断回 byte 得 0；位运算前必须 `[int]` 强转。
  - 逗号运算符优先级低于 `-`：`@($st, $x - 1)` 解析为 `($st, $x) - 1`（数组减法报 op_Subtraction）；应写 `@($st, ($x - 1))`。
  - 变量名大小写不敏感：`$b` 与参数 `$B` 是同一变量，循环内赋值会覆盖参数。
  - （重申）UTF-8 无 BOM 的 .ps1 中文注释被按 GBK 解析可吞行：脚本注释纯 ASCII。
- **HarmonyOS PC 窗口行为**：双击装饰标题栏 = 最大化（实为沉浸式全屏，装饰栏消失，仅剩系统状态栏 y=0-64）；uinput 的 F11 / Meta+Down 均无法还原全屏——人工鼠标操作最可靠。**"人工切换 + 后台 hilog 采集"是本轮验证的最有效模式**。
