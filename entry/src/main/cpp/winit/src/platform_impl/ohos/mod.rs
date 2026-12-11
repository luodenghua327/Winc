//! The OHOS backend (P1 fork addition).
//!
//! Modeled on the Android backend: a single implicit window, an event loop pumped on a
//! dedicated thread, and events **injected** from the ArkTS/C++ bridge through the entry
//! points re-exported by [`crate::platform::ohos`]. Unlike Android there is no glue crate
//! owning the main entry point -- the `winc-ohos` glue spawns the thread that runs the
//! event loop, and the XComponent callbacks (surface lifecycle, key, mouse, touch) cross
//! the C ABI into the injection functions below, which push onto a global queue guarded
//! by a condvar that wakes the pump.
//!
//! Startup contract (enforced by the glue, not checked here): the bridge injects
//! `resized`/`scale_factor` **before** starting the event loop thread, so the implicit
//! window has a size from the first layout pass.

use std::cell::Cell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use tracing::{debug, trace, warn};

use crate::cursor::Cursor;
use crate::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
use crate::error;
use crate::error::EventLoopError;
use crate::event::{
    self, Force, Ime, InnerSizeWriter, MouseButton, MouseScrollDelta, StartCause, TouchPhase,
};
use crate::event_loop::{self, ActiveEventLoop as RootAEL, ControlFlow, DeviceEvents};
use crate::keyboard::{Key, ModifiersKeys, ModifiersState};
use crate::platform::pump_events::PumpStatus;
use crate::platform_impl::Fullscreen;
use crate::window::{
    self, CursorGrabMode, CustomCursor, CustomCursorSource, ImePurpose, ResizeDirection, Theme,
    WindowButtons, WindowLevel,
};

mod keycodes;

pub(crate) use crate::cursor::{
    NoCustomCursor as PlatformCustomCursor, NoCustomCursor as PlatformCustomCursorSource,
};
pub(crate) use crate::icon::NoIcon as PlatformIcon;

/// Modifier bitmask bit for Ctrl, as consumed by [`inject_keyboard_event`] and friends.
pub const MODIFIER_CTRL: u32 = 1;
/// Modifier bitmask bit for Shift.
pub const MODIFIER_SHIFT: u32 = 2;
/// Modifier bitmask bit for Alt.
pub const MODIFIER_ALT: u32 = 4;
/// Modifier bitmask bit for Meta/Super.
pub const MODIFIER_SUPER: u32 = 8;

/// Injected events waiting to be drained by the event loop pump.
enum InjectedEvent {
    Resumed,
    Suspended,
    Resized(u32, u32),
    ScaleChanged(f64),
    Focused(bool),
    CloseRequested,
    Keyboard {
        keycode: i32,
        pressed: bool,
        repeat: bool,
        modifiers: ModifiersState,
        capslock: bool,
    },
    CursorMoved {
        x: f64,
        y: f64,
        modifiers: ModifiersState,
    },
    MouseInput {
        button: MouseButton,
        pressed: bool,
        modifiers: ModifiersState,
    },
    MouseWheel {
        notches: f64,
        modifiers: ModifiersState,
    },
    Touch {
        phase: TouchPhase,
        x: f64,
        y: f64,
        id: u64,
        force: Option<Force>,
    },
    /// Modifier state pushed directly (no accompanying input event): used by the
    /// C++ shell to clear tracked modifiers on focus loss, so a modifier whose
    /// key-up was swallowed by a focus steal cannot stay latched forever.
    Modifiers(ModifiersState),
    Ime(Ime),
    /// 拖入的文件/目录经过窗口（P4-B 拖放桥，enter/move 高频）：合成
    /// `CursorMoved`（更新 winc-app 的 `pointer.mouse`——ohos `drop_point()`
    /// 无系统可查，回退此值）+ `HoveredFile`（开启 file_drop 的 60Hz 落点跟踪）。
    DragHover {
        x: f64,
        y: f64,
    },
    /// 拖入物离开窗口或拖拽取消（接收方无 DRAG_END，ArkTS onDragLeave 代替）。
    DragLeave,
    /// 拖入物在窗口内松手：先合成 `CursorMoved` 让 `drop_file()` 的
    /// `drop_point()` 取到精确落点，再逐 path 发 `DroppedFile`（上游
    /// 多文件多次发的语义）。
    DragDrop {
        x: f64,
        y: f64,
        paths: Vec<PathBuf>,
    },
}

// Global bridge state. The event loop owns no window; the implicit window's observable
// state lives here so the injection entry points (called from foreign threads) and the
// `Window` methods (called from the event loop thread) share one source of truth.
static EVENT_QUEUE: Mutex<VecDeque<InjectedEvent>> = Mutex::new(VecDeque::new());
static QUEUE_CVAR: Condvar = Condvar::new();
static REDRAW_REQUESTED: AtomicBool = AtomicBool::new(false);
static WINDOW_SIZE: Mutex<(u32, u32)> = Mutex::new((0, 0));
static SCALE_FACTOR: Mutex<f64> = Mutex::new(1.0);
static FOCUSED: AtomicBool = AtomicBool::new(false);
static IME_ALLOWED: AtomicBool = AtomicBool::new(false);
static IME_CURSOR_AREA: Mutex<Option<(f64, f64, f64, f64)>> = Mutex::new(None);
static NATIVE_WINDOW: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

fn lock_queue() -> std::sync::MutexGuard<'static, VecDeque<InjectedEvent>> {
    EVENT_QUEUE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn push_event(event: InjectedEvent) {
    lock_queue().push_back(event);
    QUEUE_CVAR.notify_all();
}

fn modifiers_from_bits(bits: u32) -> ModifiersState {
    let mut modifiers = ModifiersState::empty();
    if bits & MODIFIER_CTRL != 0 {
        modifiers |= ModifiersState::CONTROL;
    }
    if bits & MODIFIER_SHIFT != 0 {
        modifiers |= ModifiersState::SHIFT;
    }
    if bits & MODIFIER_ALT != 0 {
        modifiers |= ModifiersState::ALT;
    }
    if bits & MODIFIER_SUPER != 0 {
        modifiers |= ModifiersState::SUPER;
    }
    modifiers
}

/// Returns the minimum `Option<Duration>`, taking into account that `None`
/// equates to an infinite timeout, not a zero timeout (so can't just use
/// `Option::min`).
fn min_timeout(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    a.map_or(b, |a_timeout| b.map_or(Some(a_timeout), |b_timeout| Some(a_timeout.min(b_timeout))))
}

struct PeekableReceiver<T> {
    recv: mpsc::Receiver<T>,
    first: Option<T>,
}

impl<T> PeekableReceiver<T> {
    pub fn from_recv(recv: mpsc::Receiver<T>) -> Self {
        Self { recv, first: None }
    }

    pub fn has_incoming(&mut self) -> bool {
        if self.first.is_some() {
            return true;
        }
        match self.recv.try_recv() {
            Ok(v) => {
                self.first = Some(v);
                true
            },
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                warn!("Channel was disconnected when checking incoming");
                false
            },
        }
    }

    pub fn try_recv(&mut self) -> Result<T, mpsc::TryRecvError> {
        if let Some(first) = self.first.take() {
            return Ok(first);
        }
        self.recv.try_recv()
    }
}

// ---------------------------------------------------------------------------
// Injection entry points (re-exported through `winit::platform::ohos`)
// ---------------------------------------------------------------------------

/// Injects surface-created/foreground state; wakes the loop with [`event::Event::Resumed`].
pub fn inject_resumed() {
    push_event(InjectedEvent::Resumed);
}

/// Injects surface-destroyed/background state; wakes the loop with [`event::Event::Suspended`].
pub fn inject_suspended() {
    push_event(InjectedEvent::Suspended);
}

/// Injects a window size change (physical pixels). Also updates the implicit window's
/// [`crate::window::Window::inner_size`] immediately, before the event is drained.
pub fn inject_resized(width: u32, height: u32) {
    *WINDOW_SIZE.lock().unwrap_or_else(PoisonError::into_inner) = (width, height);
    push_event(InjectedEvent::Resized(width, height));
}

/// Injects a scale-factor change; also updates the implicit window's
/// [`crate::window::Window::scale_factor`] immediately.
pub fn inject_scale_factor(scale: f64) {
    *SCALE_FACTOR.lock().unwrap_or_else(PoisonError::into_inner) = scale;
    push_event(InjectedEvent::ScaleChanged(scale));
}

/// Injects a keyboard-focus change.
pub fn inject_focused(focused: bool) {
    FOCUSED.store(focused, Ordering::Release);
    push_event(InjectedEvent::Focused(focused));
}

/// Injects a window-close request (system window close / back navigation).
pub fn inject_close_requested() {
    push_event(InjectedEvent::CloseRequested);
}

/// Injects a keyboard event.
///
/// `keycode` is an `OH_NativeXComponent_KeyCode`; `modifiers` is a bitmask of
/// [`MODIFIER_CTRL`]/[`MODIFIER_SHIFT`]/[`MODIFIER_ALT`]/[`MODIFIER_SUPER`]; `capslock`
/// flips the case of letter keys on top of Shift.
pub fn inject_keyboard_event(
    keycode: i32,
    pressed: bool,
    repeat: bool,
    modifiers: u32,
    capslock: bool,
) {
    push_event(InjectedEvent::Keyboard {
        keycode,
        pressed,
        repeat,
        modifiers: modifiers_from_bits(modifiers),
        capslock,
    });
}

/// Injects a pointer move (physical pixels, window-relative).
pub fn inject_cursor_moved(x: f64, y: f64, modifiers: u32) {
    push_event(InjectedEvent::CursorMoved { x, y, modifiers: modifiers_from_bits(modifiers) });
}

/// Injects a modifier-state change without an accompanying input event.
///
/// `modifiers` is a bitmask of [`MODIFIER_CTRL`]/[`MODIFIER_SHIFT`]/[`MODIFIER_ALT`]/
/// [`MODIFIER_SUPER`]. The event loop emits a `ModifiersChanged` for it on the next
/// pump; used by the C++ shell's focus/blur handlers to un-latch stuck modifiers.
pub fn inject_modifiers(modifiers: u32) {
    push_event(InjectedEvent::Modifiers(modifiers_from_bits(modifiers)));
}

/// Injects a mouse button press/release. `button` is an index into the
/// [`MouseButton`] order `0..=4` = Left, Right, Middle, Back, Forward.
pub fn inject_mouse_input(button: u8, pressed: bool, modifiers: u32) {
    let button = match button {
        0 => MouseButton::Left,
        1 => MouseButton::Right,
        2 => MouseButton::Middle,
        3 => MouseButton::Back,
        4 => MouseButton::Forward,
        _ => return,
    };
    push_event(InjectedEvent::MouseInput {
        button,
        pressed,
        modifiers: modifiers_from_bits(modifiers),
    });
}

/// Injects a vertical mouse-wheel scroll in notches (positive scrolls up).
pub fn inject_mouse_wheel(notches: f64, modifiers: u32) {
    push_event(InjectedEvent::MouseWheel { notches, modifiers: modifiers_from_bits(modifiers) });
}

/// Injects a touch update. `phase` is `0..=3` = Started, Moved, Ended, Cancelled.
pub fn inject_touch(phase: u8, x: f64, y: f64, id: u64, force: f32) {
    let phase = match phase {
        0 => TouchPhase::Started,
        1 => TouchPhase::Moved,
        2 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    let force = (force >= 0.0).then(|| Force::Normalized(f64::from(force)));
    push_event(InjectedEvent::Touch { phase, x, y, id, force });
}

/// Attaches the `OHNativeWindow` pointer behind the implicit window, making raw window
/// handles available. Optional; without it `window_handle()` reports
/// [`raw_window_handle::HandleError::Unavailable`].
pub fn attach_native_window(window: *mut c_void) {
    NATIVE_WINDOW.store(window, Ordering::Release);
}

/// Detaches the `OHNativeWindow` pointer (surface destroyed): clears the stored handle so
/// `window_handle()` reports [`raw_window_handle::HandleError::Unavailable`] instead of
/// handing out a dangling pointer. Injection events keep working (buffered).
pub fn detach_native_window() {
    NATIVE_WINDOW.store(std::ptr::null_mut(), Ordering::Release);
}

/// Takes the IME cursor area last reported through
/// [`crate::window::Window::set_ime_cursor_area`] (physical pixel `(x, y, w, h)`), if any.
/// Consumed by the IME bridge to place the candidate window.
pub fn take_ime_cursor_area() -> Option<(f64, f64, f64, f64)> {
    IME_CURSOR_AREA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
}

/// Returns whether IME input is currently allowed (see
/// [`crate::window::Window::set_ime_allowed`]); consumed by the IME bridge.
pub fn is_ime_allowed() -> bool {
    IME_ALLOWED.load(Ordering::Acquire)
}

/// IME bridge injection (T024, framework channel): text committed through
/// `InputMethodController.on('insertText')` becomes `WindowEvent::Ime(Commit)`
/// for winc-app's existing insertion path (`insert_typed_text`).
pub fn inject_ime_commit(text: String) {
    push_event(InjectedEvent::Ime(Ime::Commit(text)));
}

/// IME bridge injection (T024, framework channel): `on('deleteLeft')` length
/// synthesizes BACKSPACE (2055, KEYCODE_DEL) press/release pairs, going through
/// winc-app's existing backspace path. Clamped to 32 for safety.
pub fn inject_ime_delete_left(count: u32) {
    for _ in 0..count.min(32) {
        push_event(InjectedEvent::Keyboard {
            keycode: 2055,
            pressed: true,
            repeat: false,
            modifiers: ModifiersState::empty(),
            capslock: false,
        });
        push_event(InjectedEvent::Keyboard {
            keycode: 2055,
            pressed: false,
            repeat: false,
            modifiers: ModifiersState::empty(),
            capslock: false,
        });
    }
}

/// IME bridge injection (T027, framework channel): `on('sendFunctionKey')` ENTER
/// (framework swallows the hardware ENTER whenever an input connection is live and
/// re-delivers it as a function key) synthesizes an ENTER (2054, KEYCODE_ENTER)
/// press/release pair, going through winc-app's existing enter key path
/// (palette execute / search dialog run / editor newline).
pub fn inject_ime_enter() {
    push_event(InjectedEvent::Keyboard {
        keycode: 2054,
        pressed: true,
        repeat: false,
        modifiers: ModifiersState::empty(),
        capslock: false,
    });
    push_event(InjectedEvent::Keyboard {
        keycode: 2054,
        pressed: false,
        repeat: false,
        modifiers: ModifiersState::empty(),
        capslock: false,
    });
}

/// Returns the current keyboard focus state (last [`inject_focused`]).
pub fn is_focused() -> bool {
    FOCUSED.load(Ordering::Acquire)
}

/// 拖放桥注入（P4-B，ArkTS 通用拖放事件）：拖入物经过窗口（onDragEnter/
/// onDragMove，物理像素窗口相对坐标）。事件循环侧合成 `WindowEvent::CursorMoved`
/// + `WindowEvent::HoveredFile`——前者持续刷新 winc-app 的 `pointer.mouse`
/// （ohos `drop_point()` 的回退数据源），后者开启 file_drop 的 60Hz 落点跟踪。
/// 不带修饰键同步（ArkTS DragEvent 不提供修饰键，避免清掉用户按住的键）。
pub fn inject_drag_hover(x: f64, y: f64) {
    push_event(InjectedEvent::DragHover { x, y });
}

/// 拖放桥注入（P4-B）：拖入物离开窗口或拖拽取消（onDragLeave；接收方无
/// onDragEnd）→ `WindowEvent::HoveredFileCancelled`，落点高亮消失。
pub fn inject_drag_leave() {
    push_event(InjectedEvent::DragLeave);
}

/// 拖放桥注入（P4-B）：拖入物在窗口内松手（onDrop）。`paths` 为 UDMF 记录
/// 反解出的真实路径（ArkTS 侧 `fileUri.FileUri(uri).path`），先合成
/// `CursorMoved` 让随后的 `DroppedFile` 在 `drop_file()` 里取到精确落点，
/// 再逐 path 发 `WindowEvent::DroppedFile`（上游多文件多次发语义）。
pub fn inject_drag_drop(x: f64, y: f64, paths: Vec<PathBuf>) {
    push_event(InjectedEvent::DragDrop { x, y, paths });
}

// ---------------------------------------------------------------------------
// Event loop
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Eq, PartialEq, Hash)]
pub struct KeyEventExtra {
    pub text_with_all_modifiers: Option<smol_str::SmolStr>,
    pub key_without_modifiers: Key,
}

pub struct EventLoop<T: 'static> {
    window_target: event_loop::ActiveEventLoop,
    user_events_sender: mpsc::Sender<T>,
    user_events_receiver: PeekableReceiver<T>, // must wake the pump whenever something gets sent
    loop_running: bool,                        // Dispatched `NewEvents<Init>`
    running: bool,                             // Surface attached
    pending_redraw: bool,
    cause: StartCause,
    last_modifiers: ModifiersState,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlatformSpecificEventLoopAttributes;

impl Default for PlatformSpecificEventLoopAttributes {
    fn default() -> Self {
        Self {}
    }
}

impl<T: 'static> EventLoop<T> {
    pub(crate) fn new(
        _attributes: &PlatformSpecificEventLoopAttributes,
    ) -> Result<Self, EventLoopError> {
        let (user_events_sender, user_events_receiver) = mpsc::channel();

        Ok(Self {
            window_target: event_loop::ActiveEventLoop {
                p: ActiveEventLoop {
                    control_flow: Cell::new(ControlFlow::default()),
                    exit: Cell::new(false),
                },
                _marker: PhantomData,
            },
            user_events_sender,
            user_events_receiver: PeekableReceiver::from_recv(user_events_receiver),
            loop_running: false,
            running: false,
            pending_redraw: false,
            cause: StartCause::Init,
            last_modifiers: ModifiersState::empty(),
        })
    }

    fn window_id() -> window::WindowId {
        window::WindowId(WindowId)
    }

    fn device_id() -> event::DeviceId {
        event::DeviceId(DeviceId)
    }

    fn sync_modifiers<F>(&mut self, modifiers: ModifiersState, callback: &mut F)
    where
        F: FnMut(event::Event<T>, &RootAEL),
    {
        if modifiers != self.last_modifiers {
            self.last_modifiers = modifiers;
            callback(
                event::Event::WindowEvent {
                    window_id: Self::window_id(),
                    event: event::WindowEvent::ModifiersChanged(event::Modifiers {
                        state: modifiers,
                        pressed_mods: ModifiersKeys::empty(),
                    }),
                },
                self.window_target(),
            );
        }
    }

    fn dispatch_injected<F>(&mut self, item: InjectedEvent, callback: &mut F)
    where
        F: FnMut(event::Event<T>, &RootAEL),
    {
        let window_event = match item {
            InjectedEvent::Resumed => {
                self.running = true;
                callback(event::Event::Resumed, self.window_target());
                return;
            },
            InjectedEvent::Suspended => {
                self.running = false;
                callback(event::Event::Suspended, self.window_target());
                return;
            },
            InjectedEvent::Resized(width, height) => {
                event::WindowEvent::Resized(PhysicalSize::new(width, height))
            },
            InjectedEvent::ScaleChanged(scale_factor) => {
                let (width, height) =
                    *WINDOW_SIZE.lock().unwrap_or_else(PoisonError::into_inner);
                let new_inner_size = Arc::new(Mutex::new(PhysicalSize::new(width, height)));
                event::WindowEvent::ScaleFactorChanged {
                    scale_factor,
                    inner_size_writer: InnerSizeWriter::new(Arc::downgrade(&new_inner_size)),
                }
            },
            InjectedEvent::Focused(focused) => event::WindowEvent::Focused(focused),
            InjectedEvent::CloseRequested => event::WindowEvent::CloseRequested,
            InjectedEvent::Keyboard { keycode, pressed, repeat, modifiers, capslock } => {
                self.sync_modifiers(modifiers, callback);
                let event = self.build_key_event(keycode, pressed, repeat, modifiers, capslock);
                event::WindowEvent::KeyboardInput {
                    device_id: Self::device_id(),
                    event,
                    is_synthetic: false,
                }
            },
            InjectedEvent::CursorMoved { x, y, modifiers } => {
                self.sync_modifiers(modifiers, callback);
                event::WindowEvent::CursorMoved {
                    device_id: Self::device_id(),
                    position: PhysicalPosition::new(x, y),
                }
            },
            InjectedEvent::MouseInput { button, pressed, modifiers } => {
                self.sync_modifiers(modifiers, callback);
                event::WindowEvent::MouseInput {
                    device_id: Self::device_id(),
                    state: if pressed {
                        event::ElementState::Pressed
                    } else {
                        event::ElementState::Released
                    },
                    button,
                }
            },
            InjectedEvent::MouseWheel { notches, modifiers } => {
                self.sync_modifiers(modifiers, callback);
                event::WindowEvent::MouseWheel {
                    device_id: Self::device_id(),
                    delta: MouseScrollDelta::LineDelta(0.0, notches as f32),
                    phase: TouchPhase::Moved,
                }
            },
            InjectedEvent::Touch { phase, x, y, id, force } => {
                event::WindowEvent::Touch(event::Touch {
                    device_id: Self::device_id(),
                    phase,
                    location: PhysicalPosition::new(x, y),
                    force,
                    id,
                })
            },
            InjectedEvent::Modifiers(modifiers) => {
                // 仅同步修饰键状态（发出 ModifiersChanged），无窗口事件。
                self.sync_modifiers(modifiers, callback);
                return;
            },
            InjectedEvent::Ime(ime) => event::WindowEvent::Ime(ime),
            InjectedEvent::DragHover { x, y } => {
                // 合成 CursorMoved：更新 winc-app 的 pointer.mouse（ohos drop_point()
                // 的回退数据源），不做修饰键同步（ArkTS DragEvent 不提供修饰键）。
                callback(
                    event::Event::WindowEvent {
                        window_id: Self::window_id(),
                        event: event::WindowEvent::CursorMoved {
                            device_id: Self::device_id(),
                            position: PhysicalPosition::new(x, y),
                        },
                    },
                    self.window_target(),
                );
                // HoveredFile：开启 file_drop 的 60Hz 落点跟踪（重复注入幂等——
                // winc-app hover_file 只在落点变化时重绘；macOS 上游本就多记录多次发）。
                callback(
                    event::Event::WindowEvent {
                        window_id: Self::window_id(),
                        event: event::WindowEvent::HoveredFile(PathBuf::new()),
                    },
                    self.window_target(),
                );
                return;
            },
            InjectedEvent::DragLeave => {
                callback(
                    event::Event::WindowEvent {
                        window_id: Self::window_id(),
                        event: event::WindowEvent::HoveredFileCancelled,
                    },
                    self.window_target(),
                );
                return;
            },
            InjectedEvent::DragDrop { x, y, paths } => {
                // 先合成 CursorMoved：drop_file() → drop_point() 回退 pointer.mouse，
                // 松手坐标先落进去，逐 path 的 DroppedFile 落点才精确。
                callback(
                    event::Event::WindowEvent {
                        window_id: Self::window_id(),
                        event: event::WindowEvent::CursorMoved {
                            device_id: Self::device_id(),
                            position: PhysicalPosition::new(x, y),
                        },
                    },
                    self.window_target(),
                );
                for path in paths {
                    callback(
                        event::Event::WindowEvent {
                            window_id: Self::window_id(),
                            event: event::WindowEvent::DroppedFile(path),
                        },
                        self.window_target(),
                    );
                }
                return;
            },
        };

        callback(
            event::Event::WindowEvent {
                window_id: Self::window_id(),
                event: window_event,
            },
            self.window_target(),
        );
    }

    fn build_key_event(
        &self,
        keycode: i32,
        pressed: bool,
        repeat: bool,
        modifiers: ModifiersState,
        capslock: bool,
    ) -> event::KeyEvent {
        let mapped = keycodes::map_keycode(keycode);
        let shift = modifiers.shift_key();

        // Letters follow Shift XOR CapsLock; everything else follows Shift only.
        let use_shift = match (&mapped.base, &mapped.shifted) {
            (Key::Character(base), Key::Character(shifted)) => {
                let letter = base.chars().next().is_some_and(char::is_alphabetic)
                    && shifted.chars().next().is_some_and(char::is_alphabetic);
                if letter && capslock {
                    !shift
                } else {
                    shift
                }
            },
            _ => shift,
        };
        let logical_key = if use_shift {
            mapped.shifted.clone()
        } else {
            mapped.base.clone()
        };

        let text = if pressed {
            logical_key.to_text().map(smol_str::SmolStr::new)
        } else {
            None
        };

        event::KeyEvent {
            state: if pressed {
                event::ElementState::Pressed
            } else {
                event::ElementState::Released
            },
            physical_key: mapped.code,
            logical_key,
            location: mapped.location,
            repeat,
            text,
            platform_specific: KeyEventExtra {
                text_with_all_modifiers: None,
                key_without_modifiers: mapped.base,
            },
        }
    }

    fn single_iteration<F>(&mut self, callback: &mut F)
    where
        F: FnMut(event::Event<T>, &RootAEL),
    {
        trace!("Mainloop iteration");

        let cause = self.cause;
        callback(event::Event::NewEvents(cause), self.window_target());

        // Drain injected events buffered by the bridge.
        loop {
            let item = lock_queue().pop_front();
            match item {
                Some(item) => self.dispatch_injected(item, callback),
                None => break,
            }
        }

        // Empty the user event buffer.
        while let Ok(event) = self.user_events_receiver.try_recv() {
            callback(event::Event::UserEvent(event), self.window_target());
        }

        if self.running {
            self.pending_redraw |= REDRAW_REQUESTED.swap(false, Ordering::AcqRel);
            if self.pending_redraw {
                self.pending_redraw = false;
                callback(
                    event::Event::WindowEvent {
                        window_id: Self::window_id(),
                        event: event::WindowEvent::RedrawRequested,
                    },
                    self.window_target(),
                );
            }
        }

        // This is always the last event we dispatch before polling again.
        callback(event::Event::AboutToWait, self.window_target());
    }

    pub fn run<F>(mut self, event_handler: F) -> Result<(), EventLoopError>
    where
        F: FnMut(event::Event<T>, &event_loop::ActiveEventLoop),
    {
        self.run_on_demand(event_handler)
    }

    pub fn run_on_demand<F>(&mut self, mut event_handler: F) -> Result<(), EventLoopError>
    where
        F: FnMut(event::Event<T>, &event_loop::ActiveEventLoop),
    {
        loop {
            match self.pump_events(None, &mut event_handler) {
                PumpStatus::Exit(0) => {
                    break Ok(());
                },
                PumpStatus::Exit(code) => {
                    break Err(EventLoopError::ExitFailure(code));
                },
                _ => {
                    continue;
                },
            }
        }
    }

    pub fn pump_events<F>(&mut self, timeout: Option<Duration>, mut callback: F) -> PumpStatus
    where
        F: FnMut(event::Event<T>, &RootAEL),
    {
        if !self.loop_running {
            self.loop_running = true;

            // Reset the internal state for the loop as we start running to
            // ensure consistent behaviour in case the loop runs and exits more
            // than once.
            self.pending_redraw = false;
            self.cause = StartCause::Init;

            // Run the initial loop iteration.
            self.single_iteration(&mut callback);
        }

        // Consider the possibility that the `StartCause::Init` iteration could
        // request to exit.
        if !self.exiting() {
            self.poll_events_with_timeout(timeout, &mut callback);
        }

        if self.exiting() {
            self.loop_running = false;

            callback(event::Event::LoopExiting, self.window_target());

            PumpStatus::Exit(0)
        } else {
            PumpStatus::Continue
        }
    }

    fn poll_events_with_timeout<F>(&mut self, timeout: Option<Duration>, mut callback: F)
    where
        F: FnMut(event::Event<T>, &RootAEL),
    {
        let start = Instant::now();

        self.pending_redraw |= REDRAW_REQUESTED.swap(false, Ordering::AcqRel);

        let has_queued = !lock_queue().is_empty();
        let has_work =
            self.running && (self.pending_redraw || self.user_events_receiver.has_incoming());

        // Block on the queue condvar until the bridge injects something, a redraw or
        // user event wakes us, or the timeout elapses. Injection and `request_redraw`
        // both notify the condvar; user events do too via `EventLoopProxy::send_event`.
        if !has_queued && !has_work {
            let control_flow_timeout = match self.control_flow() {
                ControlFlow::Wait => None,
                ControlFlow::Poll => Some(Duration::ZERO),
                ControlFlow::WaitUntil(wait_deadline) => {
                    Some(wait_deadline.saturating_duration_since(start))
                },
            };

            let wait = min_timeout(control_flow_timeout, timeout).filter(|wait| !wait.is_zero());
            match wait {
                Some(wait) => {
                    let guard = lock_queue();
                    if guard.is_empty() {
                        let _unused = QUEUE_CVAR
                            .wait_timeout(guard, wait)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                },
                // `ControlFlow::Wait` with nothing pending: block until an injected event,
                // user event or redraw request notifies the condvar. Without this the
                // loop spins and burns a full core (observed on device: the winc-app
                // thread sat in state R with utime climbing ~100%/s at the idle start
                // page).
                None => {
                    let guard = lock_queue();
                    if guard.is_empty() {
                        let _unused =
                            QUEUE_CVAR.wait(guard).unwrap_or_else(PoisonError::into_inner);
                    }
                },
            }
        }

        self.cause = match self.control_flow() {
            ControlFlow::Poll => StartCause::Poll,
            ControlFlow::Wait => StartCause::WaitCancelled { start, requested_resume: None },
            ControlFlow::WaitUntil(deadline) => {
                if Instant::now() < deadline {
                    StartCause::WaitCancelled { start, requested_resume: Some(deadline) }
                } else {
                    StartCause::ResumeTimeReached { start, requested_resume: deadline }
                }
            },
        };

        self.single_iteration(&mut callback);
    }

    pub fn window_target(&self) -> &event_loop::ActiveEventLoop {
        &self.window_target
    }

    pub fn create_proxy(&self) -> EventLoopProxy<T> {
        EventLoopProxy { user_events_sender: self.user_events_sender.clone() }
    }

    fn control_flow(&self) -> ControlFlow {
        self.window_target.p.control_flow()
    }

    fn exiting(&self) -> bool {
        self.window_target.p.exiting()
    }
}

pub struct EventLoopProxy<T: 'static> {
    user_events_sender: mpsc::Sender<T>,
}

impl<T: 'static> Clone for EventLoopProxy<T> {
    fn clone(&self) -> Self {
        EventLoopProxy { user_events_sender: self.user_events_sender.clone() }
    }
}

impl<T: 'static> EventLoopProxy<T> {
    pub fn send_event(&self, event: T) -> Result<(), event_loop::EventLoopClosed<T>> {
        self.user_events_sender
            .send(event)
            .map_err(|err| event_loop::EventLoopClosed(err.0))?;
        QUEUE_CVAR.notify_all();
        Ok(())
    }
}

pub struct ActiveEventLoop {
    control_flow: Cell<ControlFlow>,
    exit: Cell<bool>,
}

impl ActiveEventLoop {
    pub fn primary_monitor(&self) -> Option<MonitorHandle> {
        Some(MonitorHandle)
    }

    pub fn create_custom_cursor(&self, source: CustomCursorSource) -> CustomCursor {
        let _ = source.inner;
        CustomCursor { inner: PlatformCustomCursor }
    }

    pub fn available_monitors(&self) -> VecDeque<MonitorHandle> {
        let mut v = VecDeque::with_capacity(1);
        v.push_back(MonitorHandle);
        v
    }

    #[inline]
    pub fn listen_device_events(&self, _allowed: DeviceEvents) {}

    #[inline]
    pub fn system_theme(&self) -> Option<Theme> {
        None
    }

    // NOTE: no rwh_05 support -- raw-window-handle 0.5 has no OHOS handle types. The
    // OHOS build only enables the `rwh_06` feature.

    #[cfg(feature = "rwh_06")]
    #[inline]
    pub fn raw_display_handle_rwh_06(
        &self,
    ) -> Result<rwh_06::RawDisplayHandle, rwh_06::HandleError> {
        Ok(rwh_06::RawDisplayHandle::Ohos(rwh_06::OhosDisplayHandle::new()))
    }

    pub(crate) fn set_control_flow(&self, control_flow: ControlFlow) {
        self.control_flow.set(control_flow)
    }

    pub(crate) fn control_flow(&self) -> ControlFlow {
        self.control_flow.get()
    }

    pub(crate) fn exit(&self) {
        self.exit.set(true)
    }

    pub(crate) fn clear_exit(&self) {
        self.exit.set(false)
    }

    pub(crate) fn exiting(&self) -> bool {
        self.exit.get()
    }

    pub(crate) fn owned_display_handle(&self) -> OwnedDisplayHandle {
        OwnedDisplayHandle
    }
}

#[derive(Clone)]
pub(crate) struct OwnedDisplayHandle;

impl OwnedDisplayHandle {
    #[cfg(feature = "rwh_06")]
    #[inline]
    pub fn raw_display_handle_rwh_06(
        &self,
    ) -> Result<rwh_06::RawDisplayHandle, rwh_06::HandleError> {
        Ok(rwh_06::RawDisplayHandle::Ohos(rwh_06::OhosDisplayHandle::new()))
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct WindowId;

impl WindowId {
    pub const fn dummy() -> Self {
        WindowId
    }
}

impl From<WindowId> for u64 {
    fn from(_: WindowId) -> Self {
        0
    }
}

impl From<u64> for WindowId {
    fn from(_: u64) -> Self {
        Self
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DeviceId;

impl DeviceId {
    pub const fn dummy() -> Self {
        DeviceId
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PlatformSpecificWindowAttributes;

pub(crate) struct Window;

impl Window {
    pub(crate) fn new(
        _el: &ActiveEventLoop,
        _window_attrs: window::WindowAttributes,
    ) -> Result<Self, error::OsError> {
        // The implicit window always exists; requested attributes are ignored (it is
        // fullscreen inside the ArkTS XComponent).
        Ok(Self {})
    }

    pub(crate) fn maybe_queue_on_main(&self, f: impl FnOnce(&Self) + Send + 'static) {
        f(self)
    }

    pub(crate) fn maybe_wait_on_main<R: Send>(&self, f: impl FnOnce(&Self) -> R + Send) -> R {
        f(self)
    }

    pub fn id(&self) -> WindowId {
        WindowId
    }

    pub fn primary_monitor(&self) -> Option<MonitorHandle> {
        Some(MonitorHandle)
    }

    pub fn available_monitors(&self) -> VecDeque<MonitorHandle> {
        let mut v = VecDeque::with_capacity(1);
        v.push_back(MonitorHandle);
        v
    }

    pub fn current_monitor(&self) -> Option<MonitorHandle> {
        Some(MonitorHandle)
    }

    pub fn scale_factor(&self) -> f64 {
        *SCALE_FACTOR.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn request_redraw(&self) {
        REDRAW_REQUESTED.store(true, Ordering::Release);
        QUEUE_CVAR.notify_all();
    }

    pub fn pre_present_notify(&self) {}

    pub fn inner_position(&self) -> Result<PhysicalPosition<i32>, error::NotSupportedError> {
        Err(error::NotSupportedError::new())
    }

    pub fn outer_position(&self) -> Result<PhysicalPosition<i32>, error::NotSupportedError> {
        Err(error::NotSupportedError::new())
    }

    pub fn set_outer_position(&self, _position: Position) {}

    pub fn inner_size(&self) -> PhysicalSize<u32> {
        let (width, height) = *WINDOW_SIZE.lock().unwrap_or_else(PoisonError::into_inner);
        PhysicalSize::new(width, height)
    }

    pub fn request_inner_size(&self, _size: Size) -> Option<PhysicalSize<u32>> {
        Some(self.inner_size())
    }

    pub fn outer_size(&self) -> PhysicalSize<u32> {
        self.inner_size()
    }

    pub fn set_min_inner_size(&self, _: Option<Size>) {}

    pub fn set_max_inner_size(&self, _: Option<Size>) {}

    pub fn resize_increments(&self) -> Option<PhysicalSize<u32>> {
        None
    }

    pub fn set_resize_increments(&self, _increments: Option<Size>) {}

    pub fn set_title(&self, _title: &str) {}

    pub fn set_transparent(&self, _transparent: bool) {}

    pub fn set_blur(&self, _blur: bool) {}

    pub fn set_visible(&self, _visibility: bool) {}

    pub fn is_visible(&self) -> Option<bool> {
        None
    }

    pub fn set_resizable(&self, _resizeable: bool) {}

    pub fn is_resizable(&self) -> bool {
        false
    }

    pub fn set_enabled_buttons(&self, _buttons: WindowButtons) {}

    pub fn enabled_buttons(&self) -> WindowButtons {
        WindowButtons::all()
    }

    pub fn set_minimized(&self, _minimized: bool) {}

    pub fn is_minimized(&self) -> Option<bool> {
        None
    }

    pub fn set_maximized(&self, _maximized: bool) {}

    pub fn is_maximized(&self) -> bool {
        // The window is always fullscreen inside the XComponent.
        true
    }

    pub fn set_fullscreen(&self, _monitor: Option<Fullscreen>) {}

    pub fn fullscreen(&self) -> Option<Fullscreen> {
        None
    }

    pub fn set_decorations(&self, _decorations: bool) {}

    pub fn is_decorated(&self) -> bool {
        true
    }

    pub fn set_window_level(&self, _level: WindowLevel) {}

    pub fn set_window_icon(&self, _window_icon: Option<crate::icon::Icon>) {}

    pub fn set_ime_cursor_area(&self, position: Position, size: Size) {
        let scale = self.scale_factor();
        let position = position.to_physical(scale);
        let size = size.to_physical(scale);
        *IME_CURSOR_AREA.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((position.x, position.y, size.width, size.height));
    }

    pub fn set_ime_allowed(&self, allowed: bool) {
        if IME_ALLOWED.swap(allowed, Ordering::AcqRel) == allowed {
            return;
        }
        // Placeholder semantics: report the Ime enable/disable transition to the
        // application immediately; the ArkTS TextInput bridge (P1 US5) consumes
        // `is_ime_allowed` to show/hide the hidden input and refines this flow.
        push_event(InjectedEvent::Ime(if allowed { Ime::Enabled } else { Ime::Disabled }));
    }

    pub fn set_ime_purpose(&self, _purpose: ImePurpose) {}

    pub fn focus_window(&self) {}

    pub fn request_user_attention(&self, _request_type: Option<window::UserAttentionType>) {}

    pub fn set_cursor(&self, _: Cursor) {}

    pub fn set_cursor_position(&self, _: Position) -> Result<(), error::ExternalError> {
        Err(error::ExternalError::NotSupported(error::NotSupportedError::new()))
    }

    pub fn set_cursor_grab(&self, _: CursorGrabMode) -> Result<(), error::ExternalError> {
        Err(error::ExternalError::NotSupported(error::NotSupportedError::new()))
    }

    pub fn set_cursor_visible(&self, _: bool) {}

    pub fn drag_window(&self) -> Result<(), error::ExternalError> {
        Err(error::ExternalError::NotSupported(error::NotSupportedError::new()))
    }

    pub fn drag_resize_window(
        &self,
        _direction: ResizeDirection,
    ) -> Result<(), error::ExternalError> {
        Err(error::ExternalError::NotSupported(error::NotSupportedError::new()))
    }

    #[inline]
    pub fn show_window_menu(&self, _position: Position) {}

    pub fn set_cursor_hittest(&self, _hittest: bool) -> Result<(), error::ExternalError> {
        Err(error::ExternalError::NotSupported(error::NotSupportedError::new()))
    }

    #[cfg(feature = "rwh_06")]
    pub fn raw_window_handle_rwh_06(&self) -> Result<rwh_06::RawWindowHandle, rwh_06::HandleError> {
        let window = NATIVE_WINDOW.load(Ordering::Acquire);
        match std::ptr::NonNull::new(window) {
            Some(window) => Ok(rwh_06::RawWindowHandle::OhosNdk(rwh_06::OhosNdkWindowHandle::new(
                window,
            ))),
            None => {
                debug!("No native window attached; raw window handle unavailable");
                Err(rwh_06::HandleError::Unavailable)
            },
        }
    }

    #[cfg(feature = "rwh_06")]
    pub fn raw_display_handle_rwh_06(
        &self,
    ) -> Result<rwh_06::RawDisplayHandle, rwh_06::HandleError> {
        Ok(rwh_06::RawDisplayHandle::Ohos(rwh_06::OhosDisplayHandle::new()))
    }

    pub fn set_theme(&self, _theme: Option<Theme>) {}

    pub fn theme(&self) -> Option<Theme> {
        None
    }

    pub fn set_content_protected(&self, _protected: bool) {}

    pub fn has_focus(&self) -> bool {
        FOCUSED.load(Ordering::Acquire)
    }

    pub fn title(&self) -> String {
        String::new()
    }

    pub fn reset_dead_keys(&self) {}
}

#[derive(Default, Clone, Debug)]
pub struct OsError;

use std::fmt::{self, Display, Formatter};
impl Display for OsError {
    fn fmt(&self, fmt: &mut Formatter<'_>) -> Result<(), fmt::Error> {
        write!(fmt, "OHOS OS Error")
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct MonitorHandle;

impl PartialOrd for MonitorHandle {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for MonitorHandle {
    fn cmp(&self, _other: &Self) -> std::cmp::Ordering {
        std::cmp::Ordering::Equal
    }
}

impl MonitorHandle {
    pub fn name(&self) -> Option<String> {
        Some("OHOS Display".to_owned())
    }

    pub fn size(&self) -> PhysicalSize<u32> {
        let (width, height) = *WINDOW_SIZE.lock().unwrap_or_else(PoisonError::into_inner);
        PhysicalSize::new(width, height)
    }

    pub fn position(&self) -> PhysicalPosition<i32> {
        (0, 0).into()
    }

    pub fn scale_factor(&self) -> f64 {
        *SCALE_FACTOR.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn refresh_rate_millihertz(&self) -> Option<u32> {
        // FIXME no way to get the real refresh rate through the XComponent interface.
        None
    }

    pub fn video_modes(&self) -> impl Iterator<Item = VideoModeHandle> {
        let size = self.size().into();
        // This is not guaranteed to be the real refresh rate (it is guaranteed to
        // support 32 bit color though).
        std::iter::once(VideoModeHandle {
            size,
            bit_depth: 32,
            refresh_rate_millihertz: 60000,
            monitor: MonitorHandle,
        })
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct VideoModeHandle {
    size: (u32, u32),
    bit_depth: u16,
    refresh_rate_millihertz: u32,
    monitor: MonitorHandle,
}

impl VideoModeHandle {
    pub fn size(&self) -> PhysicalSize<u32> {
        self.size.into()
    }

    pub fn bit_depth(&self) -> u16 {
        self.bit_depth
    }

    pub fn refresh_rate_millihertz(&self) -> u32 {
        self.refresh_rate_millihertz
    }

    pub fn monitor(&self) -> MonitorHandle {
        self.monitor.clone()
    }
}

// P1 test batch (winit/PATCHES.md): host unit tests. The backend is pure std, so
// `cargo test` on any host compiles it through the `test` gate on `platform_impl::mod`
// (the active platform backend stays the host's own). Tests touching the module
// statics (EVENT_QUEUE & co.) serialize on TEST_LOCK because the default harness runs
// tests on parallel threads.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::ElementState;
    use crate::keyboard::{KeyCode, KeyLocation, PhysicalKey};
    use smol_str::SmolStr;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn new_loop<T: 'static>() -> EventLoop<T> {
        EventLoop::<T>::new(&PlatformSpecificEventLoopAttributes::default())
            .expect("failed to create OHOS test event loop")
    }

    fn take_all<T>(seen: &Mutex<Vec<T>>) -> Vec<T> {
        std::mem::take(&mut *seen.lock().unwrap_or_else(PoisonError::into_inner))
    }

    #[test]
    fn modifier_bits_map_to_state() {
        assert!(modifiers_from_bits(0).is_empty());

        let ctrl = modifiers_from_bits(MODIFIER_CTRL);
        assert!(ctrl.control_key());
        assert!(!ctrl.shift_key());
        assert!(!ctrl.alt_key());
        assert!(!ctrl.super_key());

        let shift = modifiers_from_bits(MODIFIER_SHIFT);
        assert!(shift.shift_key());

        let alt = modifiers_from_bits(MODIFIER_ALT);
        assert!(alt.alt_key());

        let meta = modifiers_from_bits(MODIFIER_SUPER);
        assert!(meta.super_key());

        let all = modifiers_from_bits(MODIFIER_CTRL | MODIFIER_SHIFT | MODIFIER_ALT | MODIFIER_SUPER);
        assert!(all.control_key());
        assert!(all.shift_key());
        assert!(all.alt_key());
        assert!(all.super_key());
    }

    #[test]
    fn injected_events_drain_in_fifo_order() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();

        inject_resized(100, 200);
        inject_focused(true);
        inject_close_requested();

        let mut event_loop = new_loop::<()>();
        let mut order: Vec<&'static str> = Vec::new();
        event_loop.single_iteration(&mut |event, _| {
            if let event::Event::WindowEvent { event: window_event, .. } = event {
                let tag = match window_event {
                    event::WindowEvent::Resized(_) => "resized",
                    event::WindowEvent::Focused(true) => "focused",
                    event::WindowEvent::Focused(false) => "unfocused",
                    event::WindowEvent::CloseRequested => "close",
                    _ => "other",
                };
                order.push(tag);
            }
        });

        assert_eq!(order, vec!["resized", "focused", "close"]);
    }

    #[test]
    fn send_event_wakes_a_waiting_pump() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();

        let mut event_loop = new_loop::<String>();
        event_loop.window_target.p.set_control_flow(ControlFlow::Wait);
        let proxy = event_loop.create_proxy();

        let seen: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let callback_seen = Arc::clone(&seen);

        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            proxy.send_event("wake".to_owned()).expect("send_event failed");
        });

        let start = Instant::now();
        let _status = event_loop.pump_events(Some(Duration::from_secs(10)), move |event, _| {
            if let event::Event::UserEvent(tag) = event {
                callback_seen.lock().unwrap_or_else(PoisonError::into_inner).push(tag);
            }
        });
        let elapsed = start.elapsed();
        sender.join().expect("sender thread panicked");

        assert!(elapsed < Duration::from_secs(5), "pump did not wake early: {elapsed:?}");
        assert_eq!(take_all(&seen), vec!["wake".to_owned()]);
    }

    #[test]
    fn injection_wakes_a_waiting_pump() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();
        FOCUSED.store(false, Ordering::Release);

        let mut event_loop = new_loop::<()>();
        event_loop.window_target.p.set_control_flow(ControlFlow::Wait);

        let injector = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            inject_focused(true);
        });

        let seen: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
        let callback_seen = Arc::clone(&seen);

        let start = Instant::now();
        let _status = event_loop.pump_events(Some(Duration::from_secs(10)), move |event, _| {
            if let event::Event::WindowEvent {
                event: event::WindowEvent::Focused(focused),
                ..
            } = event
            {
                let tag = if focused { "focused" } else { "unfocused" };
                callback_seen.lock().unwrap_or_else(PoisonError::into_inner).push(tag);
            }
        });
        let elapsed = start.elapsed();
        injector.join().expect("injector thread panicked");

        assert!(elapsed < Duration::from_secs(5), "pump did not wake early: {elapsed:?}");
        assert_eq!(take_all(&seen), vec!["focused"]);
        assert!(is_focused());
    }

    #[test]
    fn ime_bridge_injections_are_paired_and_clamped() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);

        // deleteLeft(2): one Backspace press/release pair per character.
        lock_queue().clear();
        inject_ime_delete_left(2);
        {
            let queue = lock_queue();
            assert_eq!(queue.len(), 4);
            for (i, item) in queue.iter().enumerate() {
                match item {
                    InjectedEvent::Keyboard { keycode, pressed, .. } => {
                        assert_eq!(*keycode, 2055, "item {i} should be Backspace");
                        assert_eq!(*pressed, i % 2 == 0, "item {i} should alternate press/release");
                    },
                    _ => panic!("expected a Keyboard event at item {i}"),
                }
            }
        }

        // deleteLeft(count) is clamped to 32 pairs.
        lock_queue().clear();
        inject_ime_delete_left(1000);
        assert_eq!(lock_queue().len(), 64);

        // sendFunctionKey ENTER: exactly one ENTER press/release pair.
        lock_queue().clear();
        inject_ime_enter();
        {
            let queue = lock_queue();
            assert_eq!(queue.len(), 2);
            match &queue[0] {
                InjectedEvent::Keyboard { keycode, pressed, .. } => {
                    assert_eq!(*keycode, 2054);
                    assert!(*pressed);
                },
                _ => panic!("expected a Keyboard event"),
            }
            match &queue[1] {
                InjectedEvent::Keyboard { keycode, pressed, .. } => {
                    assert_eq!(*keycode, 2054);
                    assert!(!*pressed);
                },
                _ => panic!("expected a Keyboard event"),
            }
        }
    }

    #[test]
    fn letter_keys_follow_shift_xor_capslock() {
        let event_loop = new_loop::<()>();

        // KEY_A = 2017: letters follow Shift XOR CapsLock.
        let cases: Vec<(ModifiersState, bool, &'static str)> = vec![
            (ModifiersState::SHIFT, false, "A"), // shift
            (ModifiersState::SHIFT, true, "a"), // shift + capslock
            (ModifiersState::empty(), true, "A"), // capslock only
            (ModifiersState::empty(), false, "a"), // neither
        ];
        for (modifiers, capslock, expected) in cases {
            let event = event_loop.build_key_event(2017, true, false, modifiers, capslock);
            assert_eq!(event.logical_key, Key::Character(SmolStr::new(expected)));
            assert_eq!(event.text, Some(SmolStr::new(expected)));
            assert_eq!(event.state, ElementState::Pressed);
            assert_eq!(event.physical_key, PhysicalKey::Code(KeyCode::KeyA));
            assert_eq!(event.location, KeyLocation::Standard);
        }

        // KEY_COMMA = 2043: non-letter keys ignore CapsLock and follow Shift only.
        let comma_caps = event_loop.build_key_event(2043, true, false, ModifiersState::empty(), true);
        assert_eq!(comma_caps.logical_key, Key::Character(SmolStr::new(",")));
        let comma_shift = event_loop.build_key_event(2043, true, false, ModifiersState::SHIFT, true);
        assert_eq!(comma_shift.logical_key, Key::Character(SmolStr::new("<")));

        // Releases carry the logical key but no text.
        let release = event_loop.build_key_event(2017, false, false, ModifiersState::SHIFT, false);
        assert_eq!(release.state, ElementState::Released);
        assert_eq!(release.logical_key, Key::Character(SmolStr::new("A")));
        assert_eq!(release.text, None);
    }

    #[test]
    fn concurrent_injection_and_user_events_all_delivered() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();

        const THREADS: usize = 8;
        const PER_THREAD: usize = 250;

        let mut event_loop = new_loop::<u32>();
        let proxy = event_loop.create_proxy();

        let mut handles = Vec::new();
        for _ in 0..THREADS {
            let proxy = proxy.clone();
            handles.push(std::thread::spawn(move || {
                for i in 0..PER_THREAD as u32 {
                    inject_keyboard_event(2017, true, false, 0, false);
                    proxy.send_event(i).expect("send_event failed");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("worker thread panicked");
        }

        let mut keyboard = 0usize;
        let mut user = 0usize;
        event_loop.single_iteration(&mut |event, _| match event {
            event::Event::WindowEvent {
                event: event::WindowEvent::KeyboardInput { .. },
                ..
            } => keyboard += 1,
            event::Event::UserEvent(_) => user += 1,
            _ => {},
        });

        assert_eq!(keyboard, THREADS * PER_THREAD);
        assert_eq!(user, THREADS * PER_THREAD);
    }

    #[test]
    fn inject_resized_updates_window_size_immediately() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();

        inject_resized(640, 480);

        // The static is updated before the event is drained (startup contract).
        let window = Window;
        assert_eq!(window.inner_size(), PhysicalSize::new(640, 480));
        assert_eq!(MonitorHandle.size(), PhysicalSize::new(640, 480));

        // The queued event still drains normally.
        let mut event_loop = new_loop::<()>();
        let mut resized = false;
        event_loop.single_iteration(&mut |event, _| {
            if let event::Event::WindowEvent { event: event::WindowEvent::Resized(size), .. } =
                event
            {
                assert_eq!(size, PhysicalSize::new(640, 480));
                resized = true;
            }
        });
        assert!(resized);
    }

    #[test]
    fn redraw_requested_is_delivered_only_while_running() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        lock_queue().clear();
        REDRAW_REQUESTED.store(false, Ordering::Release);

        let mut event_loop = new_loop::<()>();
        let window = Window;
        window.request_redraw();

        // Not running (no Resumed yet): the redraw request is kept but not delivered.
        let mut redraws = 0usize;
        event_loop.single_iteration(&mut |event, _| {
            if let event::Event::WindowEvent {
                event: event::WindowEvent::RedrawRequested,
                ..
            } = event
            {
                redraws += 1;
            }
        });
        assert_eq!(redraws, 0);

        // After Resumed the pending redraw is delivered in the same iteration's tail.
        inject_resumed();
        let mut resumed = false;
        event_loop.single_iteration(&mut |event, _| match event {
            event::Event::Resumed => resumed = true,
            event::Event::WindowEvent {
                event: event::WindowEvent::RedrawRequested,
                ..
            } => redraws += 1,
            _ => {},
        });
        assert!(resumed);
        assert_eq!(redraws, 1);

        // A redraw request while running is delivered on the next iteration.
        window.request_redraw();
        event_loop.single_iteration(&mut |event, _| {
            if let event::Event::WindowEvent {
                event: event::WindowEvent::RedrawRequested,
                ..
            } = event
            {
                redraws += 1;
            }
        });
        assert_eq!(redraws, 2);
    }
}
