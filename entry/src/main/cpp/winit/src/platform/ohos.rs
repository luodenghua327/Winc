//! # OHOS
//!
//! Entry points for the OpenHarmony backend (P1 fork addition).
//!
//! The OHOS backend has no glue crate owning the process entry point: the host app (the
//! `winc-ohos` glue in this project) runs the [`EventLoop`] on a dedicated thread and
//! forwards the ArkUI XComponent callbacks across the C ABI into the injection functions
//! below. They push onto the backend's event queue and wake the pump.
//!
//! Startup contract: call [`inject_resized`] and [`inject_scale_factor`] **before**
//! starting the event loop thread so the implicit window has a size from the first
//! layout pass. Then map the XComponent callbacks like this:
//!
//! | XComponent callback | Injection |
//! |---|---|
//! | `OnSurfaceChanged` | [`inject_resized`] |
//! | `OnSurfaceCreated` / `OnSurfaceDeleted` | [`inject_resumed`] / [`inject_suspended`] |
//! | key event callback | [`inject_keyboard_event`] |
//! | mouse event callback | [`inject_cursor_moved`] / [`inject_mouse_input`] |
//! | axis (wheel) event callback | [`inject_mouse_wheel`] |
//! | touch event callback | [`inject_touch`] |
//! | window focus / close | [`inject_focused`] / [`inject_close_requested`] |
//!
//! The IME bridge consumes [`is_ime_allowed`] / [`take_ime_cursor_area`] (driven by
//! [`crate::window::Window::set_ime_allowed`] / `set_ime_cursor_area`) and feeds
//! committed text / backspace / ENTER back through [`inject_ime_commit`] /
//! [`inject_ime_delete_left`] / [`inject_ime_enter`] (T024/T027 framework channel:
//! `InputMethodController.on('insertText')` / `on('deleteLeft')` /
//! `on('sendFunctionKey')` → NAPI → C ABI → here). The synthesised events ride the
//! global injected-event queue.
//!
//! The drag-and-drop bridge (P4-B) feeds UDMF drags from the ArkTS
//! `onDragEnter`/`onDragMove`/`onDragLeave`/`onDrop` handlers through
//! [`inject_drag_hover`] / [`inject_drag_leave`] / [`inject_drag_drop`]:
//! hover synthesises `CursorMoved` (keeps winc-app's `pointer.mouse` live while
//! the system suppresses real mouse events) + `HoveredFile` (starts file_drop's
//! 60 Hz drop-zone tracking); drop synthesises `CursorMoved` for an exact drop
//! point, then one `DroppedFile` per path (upstream multi-file semantics).
//!
//! # Instance slots (P4-A multiton, ABI v11 Step 2)
//!
//! Multiple app instances (one per OS window / UIAbility) share one process, each
//! with its own event-loop thread. Every injection entry point takes the instance
//! `slot` as its first parameter (out-of-range slots are dropped silently), and
//! the glue sets each loop thread's slot through [`set_current_slot`] before the
//! loop is built; [`current_slot`] reports it (default 0). [`MAX_SLOTS`] is the
//! slot upper bound (matches `WINC_MAX_SLOTS` in xcomp.h).

pub use crate::platform_impl::{
    attach_native_window, current_slot, detach_native_window, inject_close_requested,
    inject_cursor_moved, inject_drag_drop, inject_drag_hover, inject_drag_leave, inject_focused,
    inject_ime_commit, inject_ime_delete_left, inject_ime_enter, inject_keyboard_event,
    inject_modifiers, inject_mouse_input, inject_mouse_wheel, inject_resized, inject_resumed,
    inject_scale_factor, inject_suspended, inject_touch, is_focused, is_ime_allowed,
    set_current_slot, take_ime_cursor_area, MAX_SLOTS, MODIFIER_ALT, MODIFIER_CTRL,
    MODIFIER_SHIFT, MODIFIER_SUPER,
};

/// P4-A multiton (ohos)：槽位复用前清除该槽的事件循环已建标志（见
/// `crate::event_loop::allow_event_loop_recreation`；胶水在重新派生同槽的
/// winc-app 线程前调用，否则复用实例的 `build()` 得到 `RecreationAttempt`）。
/// 仅 ohos 目标存在（宿主测试构建不编译根 crate 的该 fn）。
#[cfg(target_env = "ohos")]
pub use crate::event_loop::allow_event_loop_recreation;
