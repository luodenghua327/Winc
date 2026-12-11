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

pub use crate::platform_impl::{
    attach_native_window, detach_native_window, inject_close_requested, inject_cursor_moved,
    inject_drag_drop, inject_drag_hover, inject_drag_leave, inject_focused, inject_ime_commit,
    inject_ime_delete_left, inject_ime_enter, inject_keyboard_event, inject_modifiers,
    inject_mouse_input, inject_mouse_wheel, inject_resized, inject_resumed,
    inject_scale_factor, inject_suspended, inject_touch, is_focused, is_ime_allowed,
    take_ime_cursor_area, MODIFIER_ALT, MODIFIER_CTRL, MODIFIER_SHIFT, MODIFIER_SUPER,
};
