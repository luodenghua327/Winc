//! ohos 剪贴板：NDK `libpasteboard`/`libudmf` C API 直连（P2 剪贴板批，2026-12-11）。
//!
//! arboard 在 ohos 上走 Linux X11/Wayland 后端，设备上没有 X11：`Clipboard::new()`
//! 失败，读剪贴板恒 `None`（真机矩阵 #9 粘贴失效的根因）。本模块用 OH_Pasteboard
//! C API（API 13+，NDK 公共库）读写系统剪贴板：
//!
//! - 读：`OH_Pasteboard_GetData` 取 `OH_UdmfData`，`GetPrimaryPlainText`/
//!   `GetPrimaryHtml` 取主记录文本；跨设备数据（`IsRemoteData`，同步未完成会阻塞）
//!   与读取失败（无权限/空剪贴板）时返回 `None`，与 arboard 失败时的行为一致。
//! - 写：`UdmfData` + `UdmfRecord` + `UdsPlainText` 组装后 `OH_Pasteboard_SetData`。
//!
//! 所有权（udmf C API 约定）：Uds 加入 Record、Record 加入 Data 后即可销毁；
//! `GetData` 返回的 `UdmfData` 由调用方销毁。
//!
//! 读取限制（真机逆向，API 26 商业分支，服务端源码不公开）：无
//! `READ_PASTEBOARD` 的应用，`GetData` 命中剪贴板服务端时按 `IsCtrlVProcess`
//! （前台窗口近期的真实 Ctrl+V 手势记录）/权限校验，没有就拒（status=201）；
//! 本应用自写的内容平时由 `libpasteboard` 客户端缓存直供（服务端无日志），但
//! 客户端缓存会在前后台切换等场景失效，失效后读自己的内容同样被拒（真机证据
//! 2026-12-11 02:37 系列，hilog `IsCtrlVProcess# windowPid is: 0`）。因此写路径
//! 在 `set_text` 成功后用 `OH_Pasteboard_GetChangeCount`（全局变更计数，随每次
//! 复制递增）缓存自写文本；读路径被拒（201）时若计数未变（剪贴板仍是本应用
//! 写入的内容）则兜底返回缓存文本——应用内复制→粘贴不再依赖服务端放行。读其
//! 他应用的内容需要 `ohos.permission.READ_PASTEBOARD`（system_basic + ACL，需
//! 签名 profile 的 acls 放行，当前自动签名未含——跨应用读取按无内容降级返回
//! `None`）。
//!
//! 读写结果经 `OH_LOG_Print`（`libhilog_ndk.z.so`，与 C++ 侧 xcomp.cpp 同
//! domain 0x0057 / tag "winc.p1"）进 hilog：Rust eprintln 不进 hilog，真机上
//! C API 的成败只能靠这里取证。

use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_uint};
use std::sync::Mutex;
use std::time::Instant;

/// `OH_Pasteboard`：剪贴板服务句柄（opaque）。
#[repr(C)]
struct Pasteboard {
    _private: [u8; 0],
}

/// `OH_UdmfData`：统一数据对象（opaque）。
#[repr(C)]
struct UdmfData {
    _private: [u8; 0],
}

/// `OH_UdmfRecord`：统一数据中的记录（opaque）。
#[repr(C)]
struct UdmfRecord {
    _private: [u8; 0],
}

/// `OH_UdsPlainText`：纯文本数据结构（opaque）。
#[repr(C)]
struct UdsPlainText {
    _private: [u8; 0],
}

/// `OH_UdsHtml`：HTML 数据结构（opaque）。
#[repr(C)]
struct UdsHtml {
    _private: [u8; 0],
}

// 剪贴板服务（`libpasteboard.so`，NDK 公共库）。
#[link(name = "pasteboard")]
unsafe extern "C" {
    fn OH_Pasteboard_Create() -> *mut Pasteboard;
    fn OH_Pasteboard_Destroy(pasteboard: *mut Pasteboard);
    fn OH_Pasteboard_IsRemoteData(pasteboard: *mut Pasteboard) -> bool;
    fn OH_Pasteboard_GetData(pasteboard: *mut Pasteboard, status: *mut c_int) -> *mut UdmfData;
    fn OH_Pasteboard_SetData(pasteboard: *mut Pasteboard, data: *mut UdmfData) -> c_int;
    fn OH_Pasteboard_GetChangeCount(pasteboard: *mut Pasteboard) -> c_uint;
}

// 统一数据对象（`libudmf.so`，NDK 公共库）。错误码 `UDMF_E_OK = 0`。
#[link(name = "udmf")]
unsafe extern "C" {
    fn OH_UdmfData_Create() -> *mut UdmfData;
    fn OH_UdmfData_Destroy(data: *mut UdmfData);
    fn OH_UdmfData_AddRecord(data: *mut UdmfData, record: *mut UdmfRecord) -> c_int;
    fn OH_UdmfData_GetPrimaryPlainText(data: *mut UdmfData, plain_text: *mut UdsPlainText) -> c_int;
    fn OH_UdmfData_GetPrimaryHtml(data: *mut UdmfData, html: *mut UdsHtml) -> c_int;
    fn OH_UdmfRecord_Create() -> *mut UdmfRecord;
    fn OH_UdmfRecord_Destroy(record: *mut UdmfRecord);
    fn OH_UdmfRecord_AddPlainText(record: *mut UdmfRecord, plain_text: *mut UdsPlainText) -> c_int;
    fn OH_UdsPlainText_Create() -> *mut UdsPlainText;
    fn OH_UdsPlainText_Destroy(plain_text: *mut UdsPlainText);
    fn OH_UdsPlainText_SetContent(plain_text: *mut UdsPlainText, content: *const c_char) -> c_int;
    fn OH_UdsPlainText_GetContent(plain_text: *mut UdsPlainText) -> *const c_char;
    fn OH_UdsHtml_Create() -> *mut UdsHtml;
    fn OH_UdsHtml_Destroy(html: *mut UdsHtml);
    fn OH_UdsHtml_GetContent(html: *mut UdsHtml) -> *const c_char;
}

// 设备侧日志（`libhilog_ndk.z.so`，NDK 公共库）。
#[link(name = "hilog_ndk.z")]
unsafe extern "C" {
    fn OH_LOG_Print(
        log_type: c_int, level: c_int, domain: c_uint, tag: *const c_char, fmt: *const c_char, ...
    ) -> c_int;
}

/// hilog 级别（`hilog/log.h`）：`LOG_DEBUG`/`LOG_INFO`/`LOG_WARN`。
const LOG_DEBUG: c_int = 3;
const LOG_INFO: c_int = 4;
const LOG_WARN: c_int = 5;
/// `OH_LOG_Print` 的日志类型：三方应用为 `LOG_APP`（0）。
const LOG_APP: c_int = 0;
/// 与 C++ 侧 xcomp.cpp 相同的 domain/tag，日志归到一处（`devecocli log` 可见）。
const HILOG_DOMAIN: c_uint = 0x0057;

/// 把 `message` 写进 hilog；构造失败（内嵌 NUL）时静默丢弃。
fn hilog(level: c_int, message: &str) {
    const TAG: &[u8] = b"winc.p1\0";
    const FMT: &[u8] = b"%{public}s\0";
    if let Ok(text) = CString::new(message) {
        unsafe {
            OH_LOG_Print(LOG_APP, level, HILOG_DOMAIN, TAG.as_ptr().cast(), FMT.as_ptr().cast(),
                text.as_ptr());
        }
    }
}

/// 剪贴板服务拒绝码（`pasteboard` 错误码 `ERR_PERMISSION_ERROR`）。
const ERR_PERMISSION_ERROR: c_int = 201;

/// `set_text` 成功后的自写缓存：全局变更计数 + 文本 + 写入时刻。读路径被服务端
/// 拒绝（201）时用计数判断剪贴板是否仍是本应用写的内容，是则兜底返回文本。
struct OwnWrite {
    count: c_uint,
    text: String,
    time: Instant,
}

/// 进程级自写缓存（`set_text` 写入，`text()` 被拒时读取兜底）。
static OWN_WRITE: Mutex<Option<OwnWrite>> = Mutex::new(None);

/// 返回剪贴板中的纯文本；无文本、跨设备未同步或无权限时返回 `None`。
pub(in crate::app) fn text() -> Option<String> {
    let (out, denied) = read(|data| {
        let plain = create_plain_text()?;
        let out = primary_text(data, plain);
        unsafe { OH_UdsPlainText_Destroy(plain) };
        out
    });
    let out = match out {
        Some(text) => Some(text),
        None if denied => own_write_fallback(),
        None => None,
    };
    let message = match &out {
        Some(text) => format!("clipboard text ok len={}", text.len()),
        None => "clipboard text none".to_owned(),
    };
    hilog(LOG_INFO, &message);
    out
}

/// 返回剪贴板中的 HTML；没有时返回 `None`。
pub(in crate::app) fn html() -> Option<String> {
    let (out, _) = read(|data| {
        let html = create_html()?;
        let mut out = None;
        if unsafe { OH_UdmfData_GetPrimaryHtml(data, html) } == 0 {
            out = c_string(unsafe { OH_UdsHtml_GetContent(html) });
        }
        unsafe { OH_UdsHtml_Destroy(html) };
        out
    });
    let message = match &out {
        Some(html) => format!("clipboard html ok len={}", html.len()),
        None => "clipboard html none".to_owned(),
    };
    hilog(LOG_DEBUG, &message);
    out
}

/// 把 `text` 写入剪贴板（替换原有内容）；返回是否写入了。
pub(in crate::app) fn set_text(text: &str) -> bool {
    let Ok(content) = CString::new(text) else {
        return false;
    };
    unsafe {
        let pasteboard = OH_Pasteboard_Create();
        let data = OH_UdmfData_Create();
        let record = OH_UdmfRecord_Create();
        let plain = OH_UdsPlainText_Create();
        let written = !pasteboard.is_null()
            && !data.is_null()
            && !record.is_null()
            && !plain.is_null()
            && OH_UdsPlainText_SetContent(plain, content.as_ptr()) == 0
            && OH_UdmfRecord_AddPlainText(record, plain) == 0
            && OH_UdmfData_AddRecord(data, record) == 0
            && OH_Pasteboard_SetData(pasteboard, data) == 0;
        // 写成功后立刻取全局变更计数：计数随每次复制递增，读路径被拒时用它判断
        // 剪贴板是否仍是本次写入（其他应用写会让计数继续前进）。
        let count = if written && !pasteboard.is_null() {
            OH_Pasteboard_GetChangeCount(pasteboard)
        } else {
            0
        };
        if !plain.is_null() {
            OH_UdsPlainText_Destroy(plain);
        }
        if !record.is_null() {
            OH_UdmfRecord_Destroy(record);
        }
        if !data.is_null() {
            OH_UdmfData_Destroy(data);
        }
        if !pasteboard.is_null() {
            OH_Pasteboard_Destroy(pasteboard);
        }
        hilog(LOG_INFO, &format!(
            "clipboard set_text len={} ok={} count={} nulls(pb/data/record/plain)={}/{}/{}/{}",
            text.len(), written, count, pasteboard.is_null(), data.is_null(), record.is_null(),
            plain.is_null()));
        if written {
            if let Ok(mut slot) = OWN_WRITE.lock() {
                *slot = Some(OwnWrite {
                    count,
                    text: text.to_owned(),
                    time: Instant::now(),
                });
            }
        }
        written
    }
}

/// 打开剪贴板取一次 `UdmfData` 交给 `take` 读内容；跨设备（同步未完成，读取会
/// 阻塞）、读取失败（无权限/空剪贴板）时返回 `None`。剪贴板数据在系统服务里，
/// 组装交给 `take` 的只是主记录的视图。返回值第二项：本次读取是否被服务端按
/// 权限拒绝（status=201，客户端缓存未直供的场景）。
fn read<T>(take: impl FnOnce(*mut UdmfData) -> Option<T>) -> (Option<T>, bool) {
    unsafe {
        let pasteboard = OH_Pasteboard_Create();
        if pasteboard.is_null() {
            hilog(LOG_WARN, "clipboard read: create pasteboard failed");
            return (None, false);
        }
        let mut out = None;
        let mut denied = false;
        if OH_Pasteboard_IsRemoteData(pasteboard) {
            hilog(LOG_INFO, "clipboard read: remote data not synced, skip");
        } else {
            let mut status: c_int = -1;
            let data = OH_Pasteboard_GetData(pasteboard, &mut status);
            if !data.is_null() {
                out = take(data);
                OH_UdmfData_Destroy(data);
            } else {
                hilog(LOG_INFO, &format!("clipboard read: GetData null status={}", status));
                denied = status == ERR_PERMISSION_ERROR;
            }
        }
        OH_Pasteboard_Destroy(pasteboard);
        (out, denied)
    }
}

/// 读被服务端拒绝（201）后的兜底：`set_text` 缓存的自写文本在全局变更计数未变
/// （剪贴板仍是本应用写的内容）时直接返回。计数拿不到（缓存与当前都为 0，API
/// 被管控或服务未计数）时只在写入后短时间内兜底，避免贴出过期内容。
fn own_write_fallback() -> Option<String> {
    let Ok(mut slot) = OWN_WRITE.lock() else {
        return None;
    };
    let Some(cached) = slot.as_ref() else {
        return None;
    };
    let cur = current_change_count();
    let elapsed = cached.time.elapsed();
    if cached.count > 0 && cur == cached.count {
        hilog(LOG_INFO, &format!(
            "clipboard own-write fallback: count={} elapsed={}ms",
            cur, elapsed.as_millis()));
        return Some(cached.text.clone());
    }
    if cached.count == 0 && cur == 0 && elapsed.as_secs() < 15 {
        hilog(LOG_WARN, &format!(
            "clipboard own-write fallback (count unavailable): elapsed={}ms",
            elapsed.as_millis()));
        return Some(cached.text.clone());
    }
    hilog(LOG_INFO, &format!(
        "clipboard own-write stale: count={}/{} elapsed={}ms",
        cached.count, cur, elapsed.as_millis()));
    *slot = None;
    None
}

/// 当前全局变更计数；剪贴板句柄创建失败时返回 0。
fn current_change_count() -> c_uint {
    unsafe {
        let pasteboard = OH_Pasteboard_Create();
        if pasteboard.is_null() {
            return 0;
        }
        let count = OH_Pasteboard_GetChangeCount(pasteboard);
        OH_Pasteboard_Destroy(pasteboard);
        count
    }
}

/// 建一个空的纯文本结构；失败（系统内存不足）时返回 `None`。
fn create_plain_text() -> Option<*mut UdsPlainText> {
    let plain = unsafe { OH_UdsPlainText_Create() };
    (!plain.is_null()).then_some(plain)
}

/// 建一个空的 HTML 结构；失败时返回 `None`。
fn create_html() -> Option<*mut UdsHtml> {
    let html = unsafe { OH_UdsHtml_Create() };
    (!html.is_null()).then_some(html)
}

/// 取 `data` 主记录中的纯文本。
fn primary_text(data: *mut UdmfData, plain: *mut UdsPlainText) -> Option<String> {
    if unsafe { OH_UdmfData_GetPrimaryPlainText(data, plain) } != 0 {
        return None;
    }
    c_string(unsafe { OH_UdsPlainText_GetContent(plain) })
}

/// 把 C 字符串转成 `String`；空指针或非法 UTF-8 时返回 `None`。
fn c_string(raw: *const c_char) -> Option<String> {
    (!raw.is_null())
        .then(|| unsafe { CStr::from_ptr(raw) }.to_str().ok().map(str::to_owned))
        .flatten()
}
