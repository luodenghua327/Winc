//! libwinc_ohos.so — Winc 鸿蒙移植 P1 的 Rust 侧 C ABI 胶水层。
//!
//! 纯 C ABI，不依赖 NAPI；由 C++ 桥接层（libentry.so）以 DT_NEEDED 方式加载。
//! 接口契约见 cpp/render_bridge.h（v11），两侧必须同步修改。
//!
//! ## 职责
//!
//! - 专用线程执行 [`winc_app::run`]（真实编辑器，替换 P0 Spike 演示面板）；
//! - surface/生命周期/键鼠/触摸事件经 C ABI 转交 winit OHOS 后端的注入 API
//!   （`winit::platform::ohos`）——注入目标是全局静态队列，事件循环启动前注入
//!   即缓冲，天然满足「surface 先于 run 启动」的时序（plan.md D5）；
//! - 呈现回调（C++ `WincPresentFrame`）经 trampoline 注册进 cpui-render fork：
//!   draw() 产出的快照（0xAARRGGBB，内存字节序 [R,G,B,A]）按当前线程的
//!   `CURRENT_SLOT` 补上槽位后整帧交给 C++ 侧的 OHNativeWindow 缓冲管理
//!   （RequestBuffer → 转换 → FlushBuffer），返回非 0 表示无空闲缓冲，按未画成
//!   帧处理重试；cpui-render 的 hook 签名（pixels,w,h）零改动；
//! - 文件面板通道（US2）：请求槽在 [`winc_app::ohos`]（ArkTS 轮询取请求 →
//!   DocumentViewPicker → 结果回投 UserEvent::Picked/PickFailed）；最近授权
//!   工作区兜底槽（T016）；
//! - IME 光标区/允许状态查询供 IME 桥（T024）轮询；反向注入通道
//!   ime_commit/ime_delete_left 把框架通道 insertText/deleteLeft 喂回
//!   winit（Ime::Commit / 合成 BACKSPACE）。
//!
//! ## 多实例槽位（P4-A multiton，ABI v11）
//!
//! 实例级入口全部带 `slot` 首参（xcomp.cpp 槽表分配，component 指针路由）。
//! Step 2 起 Rust 侧状态 per-slot 化：每槽一个 winc-app 线程（线程名带槽号），
//! 线程启动即设定两个 thread-local 槽位——本 crate 的呈现路由 `CURRENT_SLOT`
//! 与 `winc_app::ohos`/winit-ohos 的 `set_current_slot`（双注册：winc-app 侧的
//! 面板请求槽/兜底槽/打开队列与 winit-ohos 侧的事件队列都按线程槽寻址）。
//! 胶水侧入口对 slot 只做范围校验（越界返回 -1/0/None，仅日志不崩溃）。
//!
//! ## 启动时序（C++ 侧，napi_init.cpp）
//!
//! 1. `winc_ohos_set_env("HOME", filesDir)` —— 配置/状态/最近列表落应用沙箱；
//! 2. `winc_ohos_set_present_fn(WincPresentFrame)`；
//! 3. `winc_ohos_set_startup_folder(slot, recent)`（可选，T016：dataPreferences
//!    读出的最近授权工作区，无原生现场时兜底打开）；
//! 4. `winc_ohos_attach_window(slot, nativeWindow, w, h, scale)`（surface 回调里
//!    同样调用）；
//! 5. `winc_ohos_start_app(slot)` —— 派生该槽的 winc-app 线程，EventLoop 在其上运行。
//!
//! ## panic 安全
//!
//! extern "C" 边界内不 panic：注入函数只做入队/原子写（锁中毒走 into_inner）；
//! [`winc_app::run`] 在自有线程运行，panic 只终止该线程，C++ 侧经
//! [`winc_ohos_app_running`] 探测。注意 `run` 内部错误路径调用 `process::exit`
//! 会终止整个应用进程（含 ArkTS 壳）——P1 接受（启动失败本就无法继续）。

use std::cell::Cell;
use std::ffi::{c_char, c_void, CStr};
use std::sync::{Mutex, PoisonError};
use std::thread::JoinHandle;

use winit::platform::ohos as winit_ohos;

/// 实例槽上限（与 xcomp.h 的 WINC_MAX_SLOTS 一致；越界 slot 一律拒绝）。
pub const MAX_SLOTS: u32 = 8;

/// slot 范围校验（Step 1：仅校验；Step 2：状态按槽隔离后语义不变）。
fn valid_slot(slot: u32) -> bool {
    slot < MAX_SLOTS
}

/// winc-app 线程句柄表（P4-A multiton，Step 2：每槽一个）。`Mutex` 包数组：
/// `winc_ohos_start_app` 要在持锁期间完成读 `is_finished()` 判活 + 写入
/// （防止并发双重启动同槽）。
static APP_THREADS: Mutex<[Option<JoinHandle<()>>; MAX_SLOTS as usize]> =
    Mutex::new([const { None }; MAX_SLOTS as usize]);

// ===================== 呈现（Rust→C++ 回调注册，v11 trampoline） =====================

/// C++ 侧整帧呈现回调类型（render_bridge.h v11）：slot 首参。
type PresentFn = extern "C" fn(slot: u32, pixels: *const u32, width: u32, height: u32) -> i32;

/// C++ 呈现回调（`WincPresentFrame`）。
static PRESENT_FN: Mutex<Option<PresentFn>> = const { Mutex::new(None) };

// 当前线程的实例槽位（呈现路由键）。cpui-render 的 hook 是进程级单例（签名
// pixels,w,h，无 slot），多实例靠它区分：每个槽位的 winc-app 线程启动时设定
// 自己的槽位，draw() 经 trampoline 补上 slot 再调 C++。
thread_local! {
    static CURRENT_SLOT: Cell<u32> = const { Cell::new(0) };
}

/// cpui-render hook 的 trampoline：按调用线程的 [`CURRENT_SLOT`] 分发到 C++
/// 呈现回调。回调未注册（理论不可达：start_app 前必注册）按未画成帧返回。
extern "C" fn present_trampoline(pixels: *const u32, width: u32, height: u32) -> i32 {
    let slot = CURRENT_SLOT.with(|cell| cell.get());
    match *PRESENT_FN.lock().unwrap_or_else(PoisonError::into_inner) {
        Some(present) => present(slot, pixels, width, height),
        None => 1,
    }
}

/// C ABI 握手版本：桥接层启动时读取并校验，防止 .so 与桥接层不匹配。
/// v5（P1）：胶水层整体重写——真实 winc-app 启动 + winit OHOS 注入面 +
/// 呈现回调注册 + IME 查询；P0 Spike 探针（render_rgba/render_text/
/// fs_probe/exec_probe/walk_scale_probe）移除（备份见 docs/.backup-p1/）。
/// v6（US2/T015）：文件面板通道——take_pick_request/pick_result/pick_failed +
/// 最近工作区兜底 set_startup_folder。
/// v7（US5/T024）：IME 桥注入回向——ime_commit/ime_delete_left（框架通道
/// insertText/deleteLeft → Ime::Commit / 合成 BACKSPACE）。
/// v9（P3 系统集成批）：系统打开桥——take_open_request（open_url/
/// open_with_default_app/reveal_in_file_manager 的 ohos 分支入队，
/// ArkTS 轮询后经 openLink/startAbility 分派）。
/// v10（P4-B 拖放批）：拖放桥注入——drag_hover/drag_leave/drag_drop
/// （ArkTS 通用拖放事件 onDragEnter/Move/Leave/onDrop 解析 UDMF 后转发；
/// native Node-API 路线真机实证不可行（registerNodeEvent 106103），事件源
/// 在 ArkTS Index.ets，hover 合成 CursorMoved+HoveredFile，drop 合成
/// CursorMoved+逐 path DroppedFile）。
/// v11（P4-A 多窗口 multiton）：实例级入口全部增加 `slot` 首参（xcomp.cpp
/// 槽表分配，component 指针路由）；呈现回调签名带 slot，经 thread-local
/// `CURRENT_SLOT` trampoline 分发（cpui-render 零改动）。Step 2：Rust 侧状态
/// per-slot 化——每槽一个 winc-app 线程（三处 thread-local 槽位注册），
/// winit-ohos 队列/EventLoop/Window 与 winc-app 面板槽/兜底槽/打开队列全部
/// 按槽隔离，`start_app` 放开全部 8 槽。
#[no_mangle]
pub extern "C" fn winc_ohos_version() -> u32 {
    11
}

/// 设置环境变量（如 `HOME` = ArkTS `context.filesDir`）。须在
/// [`winc_ohos_start_app`] 之前、其余线程最少时调用（setvar 的线程安全由
/// 调用时序保证）。返回 0 成功，非 0 参数为空。
#[no_mangle]
pub extern "C" fn winc_ohos_set_env(name: *const c_char, value: *const c_char) -> i32 {
    if name.is_null() || value.is_null() {
        return -1;
    }
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned();
    let value = unsafe { CStr::from_ptr(value) }.to_string_lossy().into_owned();
    std::env::set_var(&name, &value);
    0
}

/// 启动 winc-app 线程（幂等，每槽独立）。返回 0 = 该槽已在运行或本次成功
/// 启动；2 = 派生失败；-1 = slot 越界（>= MAX_SLOTS）。
///
/// 槽位复用（P4-A Step 3）：已结束的线程（run 返回/panic）先 take + join
/// 回收（已结束故 join 立即返回，持锁安全）再重新 spawn——同槽号新实例
/// （onDestroy stopApp 注入 CloseRequested 退出旧线程 → releaseSlot 归还
/// → 新实例 claim 同槽）可再次启动。运行中的线程不重启（幂等）。
///
/// 线程闭包先做三处槽位注册再进 [`winc_app::run`]：本 crate 的呈现路由
/// `CURRENT_SLOT`、`winc_app::ohos::set_current_slot`、winit-ohos 的
/// `set_current_slot`（双 thread-local）——winc-app 线程上的全部状态寻址
/// （面板槽/兜底槽/打开队列/事件队列/EventLoop/Window/代理）由此落在该槽。
#[no_mangle]
pub extern "C" fn winc_ohos_start_app(slot: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    let mut threads = APP_THREADS.lock().unwrap_or_else(PoisonError::into_inner);
    let slot_entry = &mut threads[slot as usize];
    if let Some(handle) = slot_entry.as_ref() {
        if !handle.is_finished() {
            return 0;
        }
        // 槽位复用：回收已结束线程（已结束故 join 立即返回）后走下方重新 spawn
        if let Some(finished) = slot_entry.take() {
            let _ = finished.join();
        }
        // 同槽新实例会重建该槽的 EventLoop：清除 winit 的该槽已建标志
        // （否则 build() 返回 RecreationAttempt → winc_app::run 里 exit(1)
        // 带崩整个共享进程；2026-12-12 真机双实例实证）。新槽标志本为
        // false，调用幂等无害。
        winit_ohos::allow_event_loop_recreation(slot);
    }
    match std::thread::Builder::new()
        .name(format!("winc-app-{slot}"))
        .spawn(move || {
            CURRENT_SLOT.with(|cell| cell.set(slot));
            if !winc_app::ohos::set_current_slot(slot) {
                return;
            }
            if !winit_ohos::set_current_slot(slot) {
                return;
            }
            winc_app::run();
        })
    {
        Ok(handle) => {
            *slot_entry = Some(handle);
            0
        }
        Err(_) => 2,
    }
}

/// winc-app 线程是否仍在运行（诊断/看门用，每槽独立）。
#[no_mangle]
pub extern "C" fn winc_ohos_app_running(slot: u32) -> u32 {
    if !valid_slot(slot) {
        return 0;
    }
    let threads = APP_THREADS.lock().unwrap_or_else(PoisonError::into_inner);
    u32::from(threads[slot as usize].as_ref().is_some_and(|handle| !handle.is_finished()))
}

// ===================== 呈现（Rust→C++ 回调注册） =====================

/// 注册整帧呈现回调（C++ `WincPresentFrame`，v11 签名带 slot）。回调参数为
/// 槽位、cpui-render 快照像素（0xAARRGGBB，内存字节序 [R,G,B,A]，紧凑行距）、
/// 宽、高（物理像素）；返回 0 = 已上屏，非 0 = 无空闲缓冲/表面失效，
/// cpui-render 按「本帧未画成」返回，调用方重试。须在 start_app 之前注册，
/// 首帧即走真上屏路径。实际注册进 cpui-render 的是 trampoline：按调用线程的
/// [`CURRENT_SLOT`] 补上槽位再分发（cpui-render hook 签名零改动）。
#[no_mangle]
pub extern "C" fn winc_ohos_set_present_fn(present: PresentFn) -> i32 {
    *PRESENT_FN.lock().unwrap_or_else(PoisonError::into_inner) = Some(present);
    cpui_render::set_present_hook(present_trampoline);
    0
}

// ===================== surface / 窗口生命周期 =====================

/// 附着 `OHNativeWindow` 并注入初始尺寸/缩放/前台态。surface 回调
/// （OnSurfaceCreated/OnSurfaceChanged）与启动时序第 4 步都调用本函数，
/// 幂等。事件循环未启动时注入即缓冲。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_attach_window(
    slot: u32,
    native_window: *mut c_void,
    width: u32,
    height: u32,
    scale: f64,
) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::attach_native_window(slot, native_window);
    winit_ohos::inject_resized(slot, width, height);
    if scale > 0.0 {
        winit_ohos::inject_scale_factor(slot, scale);
    }
    winit_ohos::inject_resumed(slot);
    // PC 形态：surface 附着即窗口可见且有焦点。API 12 的 surface show 回调只在
    // hide→show 转换时触发（真机观测：启动不触发），不在此注入焦点的话 winc-app
    // 永远认为窗口失焦——光标不绘制、不闪烁（blink 门控要求 window.focused）。
    // 后台切换的失焦/复焦由 OnSurfaceHide/Show 回调对称维护。
    winit_ohos::inject_focused(slot, true);
    0
}

/// surface 销毁：清空该槽的原生窗口句柄（window_handle 之后报 Unavailable，
/// 避免交出悬垂指针）并注入后台态。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_detach_window(slot: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::detach_native_window(slot);
    winit_ohos::inject_focused(slot, false);
    winit_ohos::inject_suspended(slot);
    0
}

/// surface 尺寸变化（物理像素）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_surface_changed(slot: u32, width: u32, height: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_resized(slot, width, height);
    0
}

/// 缩放系数变化（displayDensity）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_scale_changed(slot: u32, scale: f64) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    if scale > 0.0 {
        winit_ohos::inject_scale_factor(slot, scale);
    }
    0
}

/// 键盘焦点变化（0 = 失焦，非 0 = 获焦）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_focused(slot: u32, focused: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_focused(slot, focused != 0);
    0
}

/// 窗口关闭请求（返回键/系统关闭）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_close_requested(slot: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_close_requested(slot);
    0
}

// ===================== 输入事件注入 =====================

/// 键盘事件。`keycode` 为 `OH_NativeXComponent_KeyCode` 原值；
/// `modifiers` 为 [`winit_ohos::MODIFIER_CTRL`]/SHIFT/ALT/SUPER 位掩码
/// （C++ 侧自跟踪，GetKeyEventModifierKeyStates 位布局未公开文档化）；
/// `capslock` 来自 `GetKeyEventCapsLockState`。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_key_event(
    slot: u32,
    keycode: i32,
    pressed: u32,
    repeat: u32,
    modifiers: u32,
    capslock: u32,
) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_keyboard_event(
        slot,
        keycode,
        pressed != 0,
        repeat != 0,
        modifiers,
        capslock != 0,
    );
    0
}

/// 指针移动（物理像素，窗口相对坐标）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_cursor_moved(slot: u32, x: f64, y: f64, modifiers: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_cursor_moved(slot, x, y, modifiers);
    0
}

/// 直接同步修饰键状态（无伴随输入事件）：C++ 焦点/失焦回调清掉自跟踪
/// 修饰键位时调用，让应用侧立即收到 ModifiersChanged(空)，避免键位
/// 抬起事件被焦点切换吞掉后修饰键永久卡住（stuck-modifier 缺陷）。
/// `modifiers` 为 MODIFIER_CTRL/SHIFT/ALT/SUPER 位掩码。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_modifiers_reset(slot: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_modifiers(slot, 0);
    0
}

/// 鼠标按键按下/抬起。`button` 为 `OH_NativeXComponent_MouseEventButton`
/// 位值（LEFT=0x01、RIGHT=0x02、MIDDLE=0x04、BACK=0x08、FORWARD=0x10），
/// 这里映射到 winit 的 MouseButton 序（Left/Right/Middle/Back/Forward）。
/// 返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_mouse_input(slot: u32, button: u32, pressed: u32, modifiers: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    let index = match button {
        0x01 => 0, // Left
        0x02 => 1, // Right
        0x04 => 2, // Middle
        0x08 => 3, // Back
        0x10 => 4, // Forward
        _ => return 0,
    };
    winit_ohos::inject_mouse_input(slot, index, pressed != 0, modifiers);
    0
}

/// 垂直滚轮（notches，正为向上）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_mouse_wheel(slot: u32, notches: f64, modifiers: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_mouse_wheel(slot, notches, modifiers);
    0
}

/// 触摸事件。`phase` 0..=3 = Started/Moved/Ended/Cancelled；`force` 为
/// 归一化压力（>=0 有效，<0 视为无压力信息）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_touch(slot: u32, phase: u32, x: f64, y: f64, id: u64, force: f32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    if phase > 3 {
        return 0;
    }
    winit_ohos::inject_touch(slot, phase as u8, x, y, id, force);
    0
}

// ===================== 拖放注入（P4-B 拖放桥） =====================

/// 拖放桥注入（P4-B）：拖入物经过窗口（ArkTS onDragEnter/onDragMove）。
/// `x`/`y` 为物理像素窗口相对坐标（ArkTS 侧 vp 坐标已乘 density）。事件循环侧
/// 合成 CursorMoved（拖拽期间系统停发真实鼠标事件，持续刷新 winc-app 的
/// pointer.mouse——ohos drop_point() 的回退数据源）+ HoveredFile（开启
/// file_drop 的 60Hz 落点跟踪）。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_drag_hover(slot: u32, x: f64, y: f64) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_drag_hover(slot, x, y);
    0
}

/// 拖放桥注入（P4-B）：拖入物离开窗口或拖拽取消（ArkTS onDragLeave；接收方
/// 无 onDragEnd）→ HoveredFileCancelled，落点高亮消失。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_drag_leave(slot: u32) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    winit_ohos::inject_drag_leave(slot);
    0
}

/// 拖放桥注入（P4-B）：拖入物在窗口内松手（ArkTS onDrop）。`paths` 为 UDMF
/// 记录反解出的真实路径数组（`count` 条，每条 UTF-8 NUL 结尾；ArkTS 侧
/// `fileUri.FileUri(uri).path` 转换）。事件循环侧先合成 CursorMoved（松手
/// 坐标先进 pointer.mouse，逐 path 的 DroppedFile 落点才精确）再逐 path 发
/// DroppedFile（上游多文件多次发语义）。`paths`/`count` 无效（空）时只合成
/// CursorMoved。返回 0 = 已注入（含空数组降级）；-1 = 参数无效/slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_drag_drop(
    slot: u32,
    x: f64,
    y: f64,
    paths: *const *const c_char,
    count: u32,
) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    if paths.is_null() {
        return -1;
    }
    let mut list: Vec<std::path::PathBuf> = Vec::new();
    for i in 0..count as usize {
        let item = unsafe { *paths.add(i) };
        if item.is_null() {
            continue;
        }
        let raw = unsafe { CStr::from_ptr(item) }.to_string_lossy().into_owned();
        if !raw.is_empty() {
            list.push(std::path::PathBuf::from(raw));
        }
    }
    winit_ohos::inject_drag_drop(slot, x, y, list);
    0
}

// ===================== IME 查询（IME 桥消费，T024） =====================

/// 编辑区当前是否允许 IME 输入（`Window::set_ime_allowed` 驱动）。
/// slot 越界返回 0。
#[no_mangle]
pub extern "C" fn winc_ohos_ime_allowed(slot: u32) -> u32 {
    if !valid_slot(slot) {
        return 0;
    }
    u32::from(winit_ohos::is_ime_allowed(slot))
}

/// 取走 `Window::set_ime_cursor_area` 上报的光标区（物理像素 x/y/w/h），
/// 一次性消费。写入 `out_area[4]`；返回 1 = 有值，0 = 无（或参数为空/slot 越界）。
#[no_mangle]
pub extern "C" fn winc_ohos_take_ime_cursor_area(slot: u32, out_area: *mut f64) -> u32 {
    if !valid_slot(slot) || out_area.is_null() {
        return 0;
    }
    match winit_ohos::take_ime_cursor_area(slot) {
        Some((x, y, w, h)) => {
            unsafe {
                *out_area = x;
                *out_area.add(1) = y;
                *out_area.add(2) = w;
                *out_area.add(3) = h;
            }
            1
        }
        None => 0,
    }
}

// ===================== IME 注入（IME 桥回向，T024） =====================

/// IME 桥注入（T024，框架通道）：`InputMethodController.on('insertText')` 提交的
/// 文本（UTF-8 NUL 结尾）→ `Ime::Commit` 喂 winc-app 既有插入路径。
/// 返回 1 = 已注入；0 = 参数为空、非 UTF-8 或 slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_ime_commit(slot: u32, text: *const c_char) -> u32 {
    if !valid_slot(slot) {
        return 0;
    }
    if text.is_null() {
        return 0;
    }
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    match std::str::from_utf8(bytes) {
        Ok(text) => {
            winit_ohos::inject_ime_commit(slot, text.to_string());
            1
        }
        Err(_) => 0,
    }
}

/// IME 桥注入（T024，框架通道）：`on('deleteLeft')` 的退格长度（字符数）——
/// 每字符合成一对 BACKSPACE（2055）按下/抬起，走 winc-app 既有退格键路径。
/// slot 越界返回 0。
#[no_mangle]
pub extern "C" fn winc_ohos_ime_delete_left(slot: u32, count: u32) -> u32 {
    if !valid_slot(slot) {
        return 0;
    }
    winit_ohos::inject_ime_delete_left(slot, count);
    0
}

/// IME 桥注入（T027，框架通道）：`on('sendFunctionKey')` 的回车——框架在有输入
/// 连接时吞掉硬件回车并以功能键回调转投；此处合成一对 ENTER（2054）按下/抬起，
/// 走 winc-app 既有回车键路径（palette 执行 / 搜索对话框运行 / 编辑器换行）。
/// slot 越界返回 0。
#[no_mangle]
pub extern "C" fn winc_ohos_ime_enter(slot: u32) -> u32 {
    if !valid_slot(slot) {
        return 0;
    }
    winit_ohos::inject_ime_enter(slot);
    0
}

// ===================== 文件面板通道（US2，T015） =====================

/// 轮询待处理的系统面板请求（ArkTS，建议 ~300ms）。请求槽在
/// [`winc_app::ohos`]（App::pick 的 ohos 分支入槽）。
/// `out_panel`：0=选文件、1=选目录、2=保存；`out_name`：保存面板的建议文件名
/// （UTF-8 NUL 结尾，可为空串）。出参无效时不读请求（请求保留在槽内）。
/// 同一请求只上报一次；请求不消费（选择结果回投仍需要槽内的 pick 与代理）。
/// 返回 1 = 有请求（出参已填好），0 = 无待处理请求/参数为空/slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_take_pick_request(
    slot: u32,
    out_panel: *mut u32,
    out_name: *mut c_char,
    out_name_len: usize,
) -> u32 {
    if !valid_slot(slot) || out_panel.is_null() || out_name.is_null() || out_name_len == 0 {
        return 0;
    }
    let Some((panel, name)) = winc_app::ohos::poll_pick_request(slot) else {
        return 0;
    };
    let bytes = name.as_bytes();
    let fill = bytes.len().min(out_name_len - 1);
    unsafe {
        *out_panel = panel.code();
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_name.cast::<u8>(), fill);
        *out_name.add(fill) = 0;
    }
    1
}

/// 回投选择结果（ArkTS Picker 完成后调用）。`path` 为选中的真实路径（UTF-8），
/// NULL/空串表示用户取消。结果经发起窗口的代理回到 `UserEvent::Picked`。
/// 重复回投/无对应请求时静默丢弃。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_pick_result(slot: u32, path: *const c_char) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    let path = if path.is_null() {
        None
    } else {
        let raw = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
        (!raw.is_empty()).then(|| std::path::PathBuf::from(raw))
    };
    winc_app::ohos::pick_result(slot, path);
    0
}

/// 回投失败与原因（ArkTS Picker 异常/无法弹出的降级路径）。回到
/// `UserEvent::PickFailed`。返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_pick_failed(slot: u32, message: *const c_char) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    let message = if message.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(message) }.to_string_lossy().into_owned()
    };
    winc_app::ohos::pick_failed(slot, message);
    0
}

/// 设置最近授权工作区（T016：ArkTS dataPreferences 读出的路径，
/// `winc_ohos_start_app` 之前调用；winc-app 的 run() 在无原生现场时兜底打开）。
/// NULL/空串表示无（不清空已设值——本函数只在启动前调用一次）。
/// 返回 0；-1 = slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_set_startup_folder(slot: u32, path: *const c_char) -> i32 {
    if !valid_slot(slot) {
        return -1;
    }
    if !path.is_null() {
        let raw = unsafe { CStr::from_ptr(path) }.to_string_lossy().into_owned();
        if !raw.is_empty() {
            winc_app::ohos::put_startup_folder(slot, std::path::PathBuf::from(raw));
        }
    }
    0
}

// ===================== 系统打开桥（P3 系统集成批） =====================

/// 轮询待处理的系统打开请求（ArkTS，建议 ~300ms，一次一条）。
/// 队列在 [`winc_app::ohos`]（`system.rs` 四个打开入口的 ohos 分支入队，
/// 容量 16 丢最旧）。与 pick 请求槽不同：取出即消费（无结果回投）。
/// `out_kind`：0=链接（http/https/mailto → 默认应用）、1=文件（默认应用打开）、
/// 2=定位（文件管理器中显示，`out_target` 传原文件路径，父目录由 ArkTS 推导）；
/// `out_target`：UTF-8 NUL 结尾的目标（URL 或本地路径）。出参无效时不消费。
/// 返回 1 = 有请求（出参已填好），0 = 无待处理请求/参数为空/slot 越界。
#[no_mangle]
pub extern "C" fn winc_ohos_take_open_request(
    slot: u32,
    out_kind: *mut u32,
    out_target: *mut c_char,
    out_target_len: usize,
) -> u32 {
    if !valid_slot(slot) || out_kind.is_null() || out_target.is_null() || out_target_len == 0 {
        return 0;
    }
    let Some((kind, target)) = winc_app::ohos::poll_open_request(slot) else {
        return 0;
    };
    let bytes = target.as_bytes();
    let fill = bytes.len().min(out_target_len - 1);
    unsafe {
        *out_kind = kind.code();
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_target.cast::<u8>(), fill);
        *out_target.add(fill) = 0;
    }
    1
}
