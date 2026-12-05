//! libwinc_ohos.so — Winc 鸿蒙移植 P0 Spike 的 Rust 侧 C ABI 入口。
//!
//! 纯 C ABI，不依赖 NAPI；由 C++ 桥接层（libentry.so）以 DT_NEEDED 方式加载。
//! - M2：版本握手
//! - M3：渐变像素填充 + 事件计数
//! - M5：文件系统实测（读写/遍历/mmap/inotify，JSON 报告）
//! - M6：cpui-render 0.1.2 fork 离屏文本渲染（真机 /system/fonts 字体）
//! - M7：winc-core + winc-syntax 真实 DFA 语法高亮上屏
//! - M8：随包 ELF exec 实测 + walk 规模复测（JSON 报告）
//!
//! 接口契约见 cpp/render_bridge.h，两侧必须同步修改。

use std::ffi::{c_char, CStr, CString};
use std::os::unix::fs::PermissionsExt;
use std::slice;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);
static TOUCH_COUNT: AtomicU32 = AtomicU32::new(0);
static MOUSE_COUNT: AtomicU32 = AtomicU32::new(0);

/// C ABI 握手版本：桥接层启动时读取并校验，防止 .so 与桥接层不匹配。
/// v4（M8）：新增 winc_ohos_exec_probe（随包 ELF exec 实测）、
/// winc_ohos_walk_scale_probe（walk 规模复测），均输出 JSON 报告。
#[no_mangle]
pub extern "C" fn winc_ohos_version() -> u32 {
    4
}

/// 用随时间平移的对角渐变填充像素（0x00RRGGBB，RGBX_8888）。
///
/// 渲染线程每帧调用一次；帧计数驱动动画，画面不动即说明渲染链路断了。
/// FFI 边界内不做可能 panic 的操作：除法均保护、指针判空后再转 slice。
#[no_mangle]
pub extern "C" fn winc_ohos_render_rgba(
    width: u32,
    height: u32,
    stride_bytes: u32,
    pixels: *mut u32,
) {
    if pixels.is_null() || width == 0 || height == 0 {
        return;
    }
    let frame = (FRAME_COUNT.fetch_add(1, Ordering::Relaxed) % 4096) as u32;
    // u32 元素的行距：stride 至少覆盖一行，异常时退回紧凑布局
    let pitch = if stride_bytes >= width.wrapping_mul(4) {
        stride_bytes / 4
    } else {
        width
    };
    let t = frame.wrapping_mul(2); // 动画速度
    for y in 0..height {
        let row_ptr = unsafe { pixels.add(y as usize * pitch as usize) };
        let row = unsafe { slice::from_raw_parts_mut(row_ptr, width as usize) };
        let gy = (y.wrapping_mul(255) / height.max(1)) & 0xFF;
        for (x, px) in row.iter_mut().enumerate() {
            let x32 = x as u32;
            let r = x32.wrapping_add(t).wrapping_mul(255).wrapping_div(width.max(1)) & 0xFF;
            let g = gy;
            let b = (x32.wrapping_add(y).wrapping_mul(255)
                .wrapping_div(width.max(1).wrapping_add(height.max(1))))
                & 0xFF;
            // 每 64px 画一条亮参考线，便于肉眼确认分辨率与平移动画
            if x % 64 == 0 || y % 64 == 0 {
                let m = 0xC0; // 亮线基准亮度
                *px = ((r / 4 + m) << 16) | ((g / 4 + m) << 8) | (b / 4 + m);
            } else {
                *px = (r << 16) | (g << 8) | b;
            }
        }
    }
}

/// 触摸事件入口：phase 为 OH_NativeXComponent_TouchEventType 枚举值，返回累计触摸数。
#[no_mangle]
pub extern "C" fn winc_ohos_on_touch(phase: u32, x: f32, y: f32) -> u32 {
    let _ = (phase, x, y); // M6+ 才真正消费坐标，M3 仅计数
    TOUCH_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

/// 鼠标事件入口：action/button 为 OH_NativeXComponent 枚举值，返回累计鼠标事件数。
#[no_mangle]
pub extern "C" fn winc_ohos_on_mouse(action: u32, button: u32, x: f32, y: f32) -> u32 {
    let _ = (action, button, x, y);
    MOUSE_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
}

#[no_mangle]
pub extern "C" fn winc_ohos_frame_count() -> u64 {
    FRAME_COUNT.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn winc_ohos_touch_count() -> u32 {
    TOUCH_COUNT.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn winc_ohos_mouse_count() -> u32 {
    MOUSE_COUNT.load(Ordering::Relaxed)
}

#[no_mangle]
pub extern "C" fn winc_ohos_reset_stats() {
    FRAME_COUNT.store(0, Ordering::Relaxed);
    TOUCH_COUNT.store(0, Ordering::Relaxed);
    MOUSE_COUNT.store(0, Ordering::Relaxed);
}

// ===================== M5：文件系统实测 =====================

/// 探测步骤上限，防止遍历失控（授权目录可能很大）。
const WALK_ENTRY_CAP: usize = 2000;
const WALK_DEPTH_CAP: usize = 8;

struct Step {
    key: &'static str,
    ok: bool,
    detail: String,
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn errno_detail(ctx: &str, e: &std::io::Error) -> String {
    let code = e.raw_os_error().unwrap_or(0);
    format!("{}失败: {} (errno={} {:?})", ctx, e, code, e.kind())
}

/// 1. 目录递归遍历：read_dir 计数（files/dirs/maxDepth），封顶防失控。
fn probe_walk(root: &std::path::Path) -> Step {
    let mut files = 0usize;
    let mut dirs = 0usize;
    let mut max_depth = 0usize;
    let mut stack: Vec<(std::path::PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let rd = match std::fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) => return Step { key: "walk", ok: false, detail: errno_detail(&format!("read_dir({}) ", dir.display()), &e) },
        };
        for entry in rd.flatten() {
            let total = files + dirs;
            if total >= WALK_ENTRY_CAP {
                break;
            }
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            if is_dir {
                dirs += 1;
                if depth + 1 < WALK_DEPTH_CAP {
                    stack.push((entry.path(), depth + 1));
                    max_depth = max_depth.max(depth + 1);
                }
            } else {
                files += 1;
                max_depth = max_depth.max(depth);
            }
        }
        if files + dirs >= WALK_ENTRY_CAP {
            break;
        }
    }
    Step {
        key: "walk",
        ok: true,
        detail: format!("遍历 files={} dirs={} maxDepth={} (cap {} 条/{} 层)", files, dirs, max_depth, WALK_ENTRY_CAP, WALK_DEPTH_CAP),
    }
}

/// 2. 读写实测：在授权目录内新建/写入/读回校验/追加/删除。
fn probe_write(root: &std::path::Path) -> Step {
    let p = root.join("winc_p0_probe.txt");
    let body = "winc-p0-fs-probe";
    if let Err(e) = std::fs::write(&p, body) {
        return Step { key: "write", ok: false, detail: errno_detail("write(新建) ", &e) };
    }
    let read_back = std::fs::read_to_string(&p);
    let append = std::fs::OpenOptions::new().append(true).open(&p).and_then(|mut f| {
        use std::io::Write;
        f.write_all(b"-appended")
    });
    let appended_len = std::fs::metadata(&p).map(|m| m.len());
    let removed = std::fs::remove_file(&p);
    let read_ok = matches!(&read_back, Ok(s) if s == body);
    let append_ok = append.is_ok() && matches!(appended_len, Ok(n) if n == (body.len() + 9) as u64);
    let remove_ok = removed.is_ok();
    let ok = read_ok && append_ok && remove_ok;
    let detail = format!(
        "新建+写入+读回校验={} 追加={} 删除={} read_err={:?}",
        read_ok, append_ok, remove_ok,
        read_back.err().map(|e| e.to_string()).unwrap_or_default()
    );
    Step { key: "write", ok, detail }
}

/// 生成文件的内容模式：content[g] = (g % 64KB) % 251（64KB 块内 i%251 循环）。
const fn chunk_pattern(g: usize) -> u8 {
    (g % (64 * 1024) % 251) as u8
}

/// 3. mmap 实测：生成 16MB 文件，memmap2 只读映射校验首/中/尾，再可写映射修改后校验。
fn probe_mmap(root: &std::path::Path) -> Step {
    const SIZE: usize = 16 * 1024 * 1024;
    let p = root.join("winc_p0_mmap.bin");
    // 生成内容：位置相关字节模式
    {
        use std::io::Write;
        let f = match std::fs::File::create(&p) {
            Ok(f) => f,
            Err(e) => return Step { key: "mmap", ok: false, detail: errno_detail("create(16MB) ", &e) },
        };
        let mut w = std::io::BufWriter::new(f);
        let chunk: Vec<u8> = (0..64 * 1024).map(|i| (i % 251) as u8).collect();
        for _ in 0..(SIZE / chunk.len()) {
            if let Err(e) = w.write_all(&chunk) {
                let _ = std::fs::remove_file(&p);
                return Step { key: "mmap", ok: false, detail: errno_detail("写入 16MB ", &e) };
            }
        }
        if let Err(e) = w.flush() {
            let _ = std::fs::remove_file(&p);
            return Step { key: "mmap", ok: false, detail: errno_detail("flush ", &e) };
        }
    }
    // 只读映射校验
    let read_ok = (|| -> std::io::Result<bool> {
        let f = std::fs::File::open(&p)?;
        let m = unsafe { memmap2::Mmap::map(&f)? };
        let mid = SIZE / 2;
        Ok(m[0] == chunk_pattern(0)
            && m[1] == chunk_pattern(1)
            && m[mid] == chunk_pattern(mid)
            && m[SIZE - 1] == chunk_pattern(SIZE - 1))
    })()
    .unwrap_or(false);
    // 可写映射修改 + 落盘校验
    let write_ok = (|| -> std::io::Result<bool> {
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&p)?;
        let mut m = unsafe { memmap2::MmapMut::map_mut(&f)? };
        let mid = SIZE / 2;
        let old = m[mid];
        m[mid] = old.wrapping_add(1);
        m.flush()?;
        Ok(std::fs::read(&p)?[mid] == old.wrapping_add(1))
    })()
    .unwrap_or(false);
    let removed = std::fs::remove_file(&p).is_ok();
    let ok = read_ok && write_ok && removed;
    let detail = format!("16MB 只读映射校验={} 可写映射+flush 校验={} 清理={} ", read_ok, write_ok, removed);
    Step { key: "mmap", ok, detail }
}

/// 4. inotify 实测（libc 原始接口，非阻塞）：watch 目录 → 新建文件 → 读事件。
fn probe_inotify(root: &std::path::Path) -> Step {
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if fd < 0 {
            return Step { key: "inotify", ok: false, detail: format!("inotify_init1 失败 errno={}", *libc::__errno_location()) };
        }
        let cpath = match CString::new(root.as_os_str().to_string_lossy().as_bytes()) {
            Ok(c) => c,
            Err(_) => {
                libc::close(fd);
                return Step { key: "inotify", ok: false, detail: "路径含 NUL，无法 watch".to_string() };
            }
        };
        let wd = libc::inotify_add_watch(fd, cpath.as_ptr(), libc::IN_CREATE | libc::IN_MODIFY | libc::IN_DELETE);
        if wd < 0 {
            let e = *libc::__errno_location();
            libc::close(fd);
            return Step { key: "inotify", ok: false, detail: format!("inotify_add_watch 失败 errno={}", e) };
        }
        // 触发事件
        let p = root.join("winc_p0_inotify.txt");
        let trigger = std::fs::write(&p, "x").and_then(|_| std::fs::remove_file(&p));
        if let Err(e) = trigger {
            libc::close(fd);
            return Step { key: "inotify", ok: false, detail: errno_detail("触发文件操作 ", &e) };
        }
        // 读取事件（非阻塞，稍微自旋等待内核入队）
        let mut buf = [0u8; 4096];
        let mut got = String::new();
        let mut ok = false;
        for _ in 0..50 {
            let n = libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len());
            if n <= 0 {
                std::thread::sleep(std::time::Duration::from_millis(2));
                continue;
            }
            let n = n as usize;
            let mut off = 0usize;
            while off + std::mem::size_of::<libc::inotify_event>() <= n {
                let ev = &*(buf.as_ptr().add(off) as *const libc::inotify_event);
                let mask = ev.mask;
                let name_ptr = buf.as_ptr().add(off + std::mem::size_of::<libc::inotify_event>());
                let name_len = ev.len as usize;
                let name = if name_len > 0 {
                    String::from_utf8_lossy(std::slice::from_raw_parts(name_ptr, name_len))
                        .trim_end_matches('\0')
                        .to_string()
                } else {
                    String::new()
                };
                got.push_str(&format!("mask=0x{:x} name={} ", mask, name));
                ok = true;
                off += std::mem::size_of::<libc::inotify_event>() + name_len;
            }
            if ok {
                break;
            }
        }
        libc::close(fd);
        Step {
            key: "inotify",
            ok,
            detail: if ok { format!("收到事件: {}", got) } else { "未收到任何事件（100ms 内）".to_string() },
        }
    }
}

/// M5 总入口：对授权目录依次执行 stat/walk/write/mmap/inotify，输出 JSON 报告。
///
/// 安全约束：路径来自 ArkTS 传入的授权目录；FFI 边界内不 panic（探测内部全部 Result 化），
/// 报告写入调用方缓冲（NUL 结尾），返回拷贝字节数；缓冲不足/参数异常返回 0。
#[no_mangle]
pub extern "C" fn winc_ohos_fs_probe(
    path: *const c_char,
    out_report: *mut c_char,
    out_report_len: usize,
) -> usize {
    if path.is_null() || out_report.is_null() || out_report_len < 64 {
        return 0;
    }
    let cstr = unsafe { CStr::from_ptr(path) };
    let path_str = cstr.to_string_lossy().into_owned();
    let root = std::path::Path::new(&path_str);

    // stat：目录是否存在 + 元数据
    let stat_step = match std::fs::metadata(root) {
        Ok(md) => Step {
            key: "stat",
            ok: md.is_dir(),
            detail: if md.is_dir() { "目录存在，可取元数据".to_string() } else { format!("不是目录: {:?}", md.file_type()) },
        },
        Err(e) => Step { key: "stat", ok: false, detail: errno_detail("metadata ", &e) },
    };

    let mut steps: Vec<Step> = vec![stat_step];
    if steps[0].ok {
        steps.push(probe_walk(root));
        steps.push(probe_write(root));
        steps.push(probe_mmap(root));
        steps.push(probe_inotify(root));
    }
    let all_ok = steps.iter().all(|s| s.ok);

    let mut json = String::with_capacity(2048);
    json.push_str("{\"path\":\"");
    json.push_str(&json_escape(&path_str));
    json.push_str("\",\"all_ok\":");
    json.push_str(if all_ok { "true" } else { "false" });
    json.push_str(",\"steps\":[");
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"k\":\"{}\",\"ok\":{},\"d\":\"{}\"}}",
            s.key,
            if s.ok { "true" } else { "false" },
            json_escape(&s.detail)
        ));
    }
    json.push_str("]}");

    let bytes = json.as_bytes();
    let copy = bytes.len().min(out_report_len - 1); // 预留 NUL
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_report as *mut u8, copy);
        *out_report.add(copy) = 0;
    }
    copy
}

// ===================== M6：cpui-render 离屏文本渲染 =====================

use std::cell::RefCell;

use cpui_render::{Font, FontSet, FontSpec, Frame, Renderer};

thread_local! {
    /// 渲染线程专属的离屏渲染器（surface 尺寸变化时重建）。
    /// cpui-render 的 FontSystem 是 `Rc` 非 Send，不能进全局 static；
    /// C++ 侧渲染线程唯一且贯穿 surface 生命周期，thread_local 语义正好。
    static OFFSCREEN: RefCell<Option<Renderer>> = const { RefCell::new(None) };
}

/// 显式字体集：OHOS 无 fontconfig，平台默认候选为空，必须指到 /system/fonts 真实文件。
/// mono 用可变字重等宽（代码），ui 用 HarmonyOS Sans SC（含 CJK，覆盖中文界面文本）。
fn ohos_font_set() -> FontSet {
    let mut set = FontSet::default();
    set.mono = vec![
        FontSpec::Path("/system/fonts/NotoSansMono[wdth,wght].ttf".into()),
        FontSpec::Path("/system/fonts/HarmonyOS_Sans_SC.ttf".into()),
    ];
    set.ui = vec![
        FontSpec::Path("/system/fonts/HarmonyOS_Sans_SC.ttf".into()),
        FontSpec::Path("/system/fonts/NotoSansCJK-Regular.ttc".into()),
        FontSpec::Path("/system/fonts/Roboto-Regular.ttf".into()),
    ];
    set
}

/// M7 演示帧：真实 winc-syntax DFA 语法高亮——标题栏、行号、按 TokenKind 配色的代码、闪烁光标、状态栏。
/// 高亮结果（文本 span + 颜色 hex）在首帧算好缓存，文本不变则零重复开销。
fn paint_m7(frame: &mut Frame<'_>, w: f32, h: f32, blink: bool) {
    use cpui_render::{Color, Rect};
    const BAR: Color = Color::hex(0x21252b);
    const WHITE: Color = Color::hex(0xffffff);
    const TITLE: Color = Color::hex(0xd7dae0);
    const COMMENT: Color = Color::hex(0x5c6370);
    const LINENO: Color = Color::hex(0x495162);
    const ACCENT: Color = Color::hex(0x61afef);
    const STR: Color = Color::hex(0x98c379);

    let clip = frame.bounds();
    frame.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0x282c34));

    // 标题栏：M7 徽标 + 中英混排标题
    frame.rect(Rect::new(0.0, 0.0, w, 40.0), BAR);
    frame.rounded(Rect::new(12.0, 10.0, 44.0, 20.0), 4.0, ACCENT);
    frame.text(Font::ui(13.0).bold(), (22.0, 25.0), "M7", WHITE, clip);
    frame.text(
        Font::ui(14.0),
        (66.0, 26.0),
        "Winc P0 · winc-syntax DFA 语法高亮 · 鸿蒙真机",
        TITLE,
        clip,
    );

    // 代码区：真实高亮 span
    let mono = Font::mono(13.0);
    let m = frame.metrics(mono);
    let line_h = (m.ascent + m.descent + 4.0).max(18.0);
    let top = 56.0;
    let lines = highlighted_sample();
    let status_h = 28.0;
    let visible = (((h - top - status_h) / line_h) as usize).min(lines.len());
    let mut cursor: Option<(f32, f32)> = None; // 光标 x + 行基线 y
    for (i, line) in lines.iter().enumerate().take(visible) {
        let baseline = top + line_h * i as f32 + m.ascent + 2.0;
        // 行号（右对齐到 x=44）
        let no = format!("{}", i + 1);
        let no_w = frame.measure(mono, &no);
        frame.text(mono, (44.0 - no_w - 8.0, baseline), &no, LINENO, clip);
        // span 序列：text() 返回绘制终点的绝对 x 坐标（x + 宽度），下一 span 直接从终点开始
        let mut x = 60.0;
        for (text, hex) in line.iter() {
            x = frame.text(mono, (x, baseline), text, Color::hex(*hex), clip);
        }
        if i == CURSOR_LINE {
            cursor = Some((x, baseline));
        }
    }

    // 闪烁块光标（每 32 帧切换，~0.5s 周期）：证明逐帧重绘活着
    if blink {
        if let Some((cx, cy)) = cursor {
            frame.rect(
                Rect::new(cx + 1.0, cy - m.ascent, 7.0, m.ascent + m.descent),
                ACCENT,
            );
        }
    }

    // 状态栏
    frame.rect(Rect::new(0.0, h - status_h, w, status_h), BAR);
    frame.text(
        Font::ui(12.0),
        (12.0, h - status_h / 2.0 + 4.0),
        "sample.rs · Rust · UTF-8 · LF · 鸿蒙 PC",
        COMMENT,
        clip,
    );
    let right = format!("winc-syntax: {} langs", winc_syntax::languages().len());
    frame.text(Font::ui(12.0), (w - 200.0, h - status_h / 2.0 + 4.0), &right, STR, clip);
}

// ===================== M7：winc-syntax 真实语法高亮 =====================

use std::sync::OnceLock;

use winc_syntax::{TokenKind, highlight_text};

/// 光标放在 sample.rs 的第几行（0 起）。
const CURSOR_LINE: usize = 30;

/// TokenKind → One Dark 风格颜色（hex，渲染时转 Color）。
/// 颜色由调用方决定——winc-syntax 只标类别，不依赖配色与主题（上游设计）。
fn token_color(kind: TokenKind) -> u32 {
    match kind {
        TokenKind::Keyword => 0xc678dd,   // 紫
        TokenKind::Builtin | TokenKind::Type => 0xe5c07b, // 黄
        TokenKind::String => 0x98c379,    // 绿
        TokenKind::Escape => 0x56b6c2,    // 青
        TokenKind::Number => 0xd19a66,    // 橙
        TokenKind::Comment => 0x5c6370,   // 灰
        TokenKind::Function => 0x61afef,  // 蓝
        TokenKind::Decorator | TokenKind::Heading => 0xe5c07b,
        TokenKind::Property | TokenKind::Attribute | TokenKind::Tag => 0xe06c75,
        TokenKind::Variable | TokenKind::Interpolation => 0xe06c75,
        TokenKind::Emphasis | TokenKind::Strong => 0xc678dd,
        TokenKind::Link => 0x61afef,
        TokenKind::Inserted => 0x98c379,
        TokenKind::Deleted | TokenKind::Warning => 0xe06c75,
        TokenKind::Separator => 0x5c6370,
        TokenKind::Text => 0xabb2bf,      // 前景
    }
}

/// 把 sample.rs 逐行高亮成 (文本, 颜色 hex) span 序列，一次性缓存。
/// 跨行状态（块注释/多行字符串）通过 LineState 逐行传递——真实编辑器语义。
fn highlighted_sample() -> &'static Vec<Vec<(String, u32)>> {
    static CACHE: OnceLock<Vec<Vec<(String, u32)>>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let language = winc_syntax::by_id("rust")
            .unwrap_or_else(|| winc_syntax::languages()[0]);
        let source = include_str!("sample.rs");
        let plain = 0xabb2bf;
        let mut out: Vec<Vec<(String, u32)>> = Vec::new();
        let mut state = language.start_state();
        for line in source.lines() {
            let mut spans: Vec<(String, u32)> = Vec::new();
            let mut tokens: Vec<winc_syntax::Token> = Vec::new();
            state = highlight_text(language, line, state, &mut tokens);
            // token 的 start/end 是行内字符偏移；未覆盖部分按普通文本绘制
            let chars: Vec<char> = line.chars().collect();
            let mut prev = 0usize;
            for token in &tokens {
                let (s, e) = (token.start.min(chars.len()), token.end.min(chars.len()));
                if s > prev {
                    spans.push((chars[prev..s].iter().collect(), plain));
                }
                if e > s {
                    spans.push((chars[s..e].iter().collect(), token_color(token.kind)));
                }
                prev = e.max(prev);
            }
            if prev < chars.len() {
                spans.push((chars[prev..].iter().collect(), plain));
            }
            // 合并相邻同色 span，减少绘制调用
            let mut merged: Vec<(String, u32)> = Vec::with_capacity(spans.len());
            for (text, hex) in spans {
                if let Some(last) = merged.last_mut() {
                    if last.1 == hex && !text.is_empty() {
                        last.0.push_str(&text);
                        continue;
                    }
                }
                merged.push((text, hex));
            }
            out.push(merged);
        }
        out
    })
}

/// M6 渲染入口：用 cpui-render fork 离屏渲染一帧文本，blit 到 OHNativeWindow 映射缓冲。
///
/// - 像素格式：snapshot 为 0xAARRGGBB（背景不透明），目标缓冲 0x00RRGGBB（RGBX_8888），blit 时去 alpha
/// - 返回 1 = 渲染成功；0 = 初始化失败（字体缺失等），C++ 侧应回退渐变
/// - 渲染线程独占调用；首次调用加载字体（mmap，一次性）
#[no_mangle]
pub extern "C" fn winc_ohos_render_text(
    width: u32,
    height: u32,
    stride_bytes: u32,
    pixels: *mut u32,
) -> u32 {
    if pixels.is_null() || width == 0 || height == 0 || width > 16384 || height > 16384 {
        return 0;
    }
    let frame_no = FRAME_COUNT.fetch_add(1, Ordering::Relaxed);
    let ok = OFFSCREEN.with_borrow_mut(|slot| {
        // 尺寸变化（surface 重建/布局变化）时重建渲染器
        let stale = slot.as_ref().is_none_or(|r| {
            let (lw, lh) = r.logical_size();
            lw as u32 != width || lh as u32 != height
        });
        if stale {
            *slot = None;
            match Renderer::offscreen_with(
                width as f32,
                height as f32,
                1.0,
                cpui_render::Color::hex(0x282c34),
                &ohos_font_set(),
            ) {
                Ok(r) => *slot = Some(r.with_threads(1)),
                Err(_) => return false,
            }
        }
        let blink = (frame_no / 32) % 2 == 0;
        let renderer = slot.as_mut().unwrap();
        renderer.draw(|frame| paint_m7(frame, width as f32, height as f32, blink));
        // blit：snapshot（0xAARRGGBB，内存字节序 [R,G,B,A]）→ RGBX_8888（内存字节序
        // [R,G,B,X]）：u32 高低位互换 R/B，丢弃 alpha，按 stride 逐行
        let snap = renderer.snapshot().unwrap();
        let pitch = if stride_bytes >= width.wrapping_mul(4) {
            stride_bytes / 4
        } else {
            width
        };
        let rows = (snap.height.min(height)) as usize;
        let cols = (snap.width.min(width)) as usize;
        for y in 0..rows {
            let dst = unsafe {
                slice::from_raw_parts_mut(pixels.add(y * pitch as usize), cols)
            };
            let src = &snap.pixels[y * snap.width as usize..y * snap.width as usize + cols];
            for (d, s) in dst.iter_mut().zip(src) {
                *d = ((*s & 0x00ff_0000) >> 16) | (*s & 0x0000_ff00) | ((*s & 0x0000_00ff) << 16);
            }
        }
        true
    });
    if ok { 1 } else { 0 }
}

// ===================== M8：进程限制 + walk 规模复测 =====================

/// M8-1 随包 ELF exec 实测：执行已拷到应用沙箱的静态 ELF，记录成败/errno/输出。
///
/// 预期（P0 假设）：失败——SELinux/W_expfd 拒绝应用沙箱内 exec；此结论决定 P2 工具链策略
/// （能否把 rustc/git 等子进程工具随包分发）。实测成功则 P2 空间大增。
#[no_mangle]
pub extern "C" fn winc_ohos_exec_probe(
    elf_path: *const c_char,
    out_report: *mut c_char,
    out_report_len: usize,
) -> usize {
    if elf_path.is_null() || out_report.is_null() || out_report_len < 64 {
        return 0;
    }
    let cstr = unsafe { CStr::from_ptr(elf_path) };
    let path_str = cstr.to_string_lossy().into_owned();
    let elf = std::path::Path::new(&path_str);

    let mut steps: Vec<Step> = Vec::new();

    // 1. 文件存在性 + chmod +x
    let chmod_ok = match std::fs::metadata(elf) {
        Ok(md) if md.is_file() => {
            match std::fs::set_permissions(elf, std::fs::Permissions::from_mode(0o700)) {
                Ok(()) => {
                    steps.push(Step { key: "chmod", ok: true, detail: "0o700 设置成功".to_string() });
                    true
                }
                Err(e) => {
                    steps.push(Step { key: "chmod", ok: false, detail: errno_detail("chmod 0700 ", &e) });
                    false
                }
            }
        }
        Ok(md) => {
            steps.push(Step { key: "chmod", ok: false, detail: format!("不是普通文件: {:?}", md.file_type()) });
            false
        }
        Err(e) => {
            steps.push(Step { key: "chmod", ok: false, detail: errno_detail("stat ELF ", &e) });
            false
        }
    };

    // 2. exec
    if chmod_ok {
        match std::process::Command::new(elf).output() {
            Ok(out) => {
                let code = out.status.code();
                let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                steps.push(Step {
                    key: "exec",
                    ok: code == Some(0),
                    detail: format!(
                        "exec 成功返回: exit={} stdout='{}' stderr='{}'",
                        code.unwrap_or(-1),
                        stdout,
                        stderr
                    ),
                });
            }
            Err(e) => {
                steps.push(Step { key: "exec", ok: false, detail: errno_detail("execve ", &e) });
            }
        }
    }

    let all_ok = steps.iter().all(|s| s.ok);
    let mut json = String::with_capacity(1024);
    json.push_str("{\"elf\":\"");
    json.push_str(&json_escape(&path_str));
    json.push_str("\",\"all_ok\":");
    json.push_str(if all_ok { "true" } else { "false" });
    json.push_str(",\"steps\":[");
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"k\":\"{}\",\"ok\":{},\"d\":\"{}\"}}",
            s.key,
            if s.ok { "true" } else { "false" },
            json_escape(&s.detail)
        ));
    }
    json.push_str("]}");

    let bytes = json.as_bytes();
    let copy = bytes.len().min(out_report_len - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_report as *mut u8, copy);
        out_report.add(copy).write(0);
    }
    copy
}

/// M8-2 walk 规模复测（M5 遗留）：在应用私有目录（无需授权）合成一棵
/// 深度 8、约 520 文件的目录树，复用 probe_walk 的 cap 逻辑验证规模/深度统计，
/// 结束清理。M5 只测过空目录，本项补真实规模数据。
#[no_mangle]
pub extern "C" fn winc_ohos_walk_scale_probe(
    base_dir: *const c_char,
    out_report: *mut c_char,
    out_report_len: usize,
) -> usize {
    if base_dir.is_null() || out_report.is_null() || out_report_len < 64 {
        return 0;
    }
    let cstr = unsafe { CStr::from_ptr(base_dir) };
    let base_str = cstr.to_string_lossy().into_owned();
    let tree = std::path::Path::new(&base_str).join("winc_m8_walk");

    // 1. 造树：3 层、每层 4 子目录，每目录 40 文件 → 4+16+64=84 目录、84*40=3360 文件
    //    外加一条 8 层深的单链（depth-8 覆盖 WALK_DEPTH_CAP）
    let mut made_files = 0usize;
    let mut made_dirs = 0usize;
    let mut build_ok = true;
    let mut build_err = String::new();
    'outer: for lvl in 0..3u32 {
        for d in 0..4u32 {
            let dir = if lvl == 0 {
                tree.join(format!("d{}", d))
            } else if lvl == 1 {
                tree.join(format!("d{}", d / 4)).join(format!("e{}", d))
            } else {
                tree.join(format!("d{}", d / 16)).join(format!("e{}", d / 4)).join(format!("f{}", d))
            };
            if let Err(e) = std::fs::create_dir_all(&dir) {
                build_ok = false;
                build_err = errno_detail(&format!("create_dir_all({}) ", dir.display()), &e);
                break 'outer;
            }
            made_dirs += 1;
            for i in 0..40u32 {
                let f = dir.join(format!("file_{}.txt", i));
                if let Err(e) = std::fs::write(&f, format!("m8 walk scale test {}", i)) {
                    build_ok = false;
                    build_err = errno_detail(&format!("write({}) ", f.display()), &e);
                    break 'outer;
                }
                made_files += 1;
            }
        }
    }
    // 8 层单链
    if build_ok {
        let mut deep = tree.join("chain");
        for i in 0..8u32 {
            deep = deep.join(format!("l{}", i));
            if let Err(e) = std::fs::create_dir_all(&deep) {
                build_ok = false;
                build_err = errno_detail(&format!("create_dir_all({}) ", deep.display()), &e);
                break;
            }
            made_dirs += 1;
        }
        if build_ok {
            if let Err(e) = std::fs::write(deep.join("deep.txt"), "bottom") {
                build_ok = false;
                build_err = errno_detail("write(deep.txt) ", &e);
            } else {
                made_files += 1;
            }
        }
    }

    let mut steps: Vec<Step> = vec![Step {
        key: "build",
        ok: build_ok,
        detail: if build_ok {
            format!("合成目录树: {} 文件 / {} 目录（含 8 层深链）", made_files, made_dirs)
        } else {
            build_err
        },
    }];

    // 2. walk 复测（复用 M5 probe_walk 的 cap 逻辑）
    if build_ok {
        steps.push(probe_walk(&tree));
    }

    // 3. 清理
    let cleanup = match std::fs::remove_dir_all(&tree) {
        Ok(()) => Step { key: "cleanup", ok: true, detail: "目录树已清理".to_string() },
        Err(e) => Step { key: "cleanup", ok: false, detail: errno_detail("remove_dir_all ", &e) },
    };
    steps.push(cleanup);

    let all_ok = steps.iter().all(|s| s.ok);
    let mut json = String::with_capacity(1024);
    json.push_str("{\"base\":\"");
    json.push_str(&json_escape(&base_str));
    json.push_str("\",\"all_ok\":");
    json.push_str(if all_ok { "true" } else { "false" });
    json.push_str(",\"steps\":[");
    for (i, s) in steps.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        json.push_str(&format!(
            "{{\"k\":\"{}\",\"ok\":{},\"d\":\"{}\"}}",
            s.key,
            if s.ok { "true" } else { "false" },
            json_escape(&s.detail)
        ));
    }
    json.push_str("]}");

    let bytes = json.as_bytes();
    let copy = bytes.len().min(out_report_len - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_report as *mut u8, copy);
        out_report.add(copy).write(0);
    }
    copy
}
