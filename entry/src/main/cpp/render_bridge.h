/*
 * render_bridge.h — C++ 桥接层与 libwinc_ohos.so 之间的 C ABI 声明（P1，v10）。
 * 与 winc-ohos/src/lib.rs 中 #[no_mangle] pub extern "C" 函数一一对应，
 * 增删接口时两侧必须同步修改。
 *
 * v5 起胶水层承载真实 winc-app，v6 增加文件面板通道（US2/T015），
 * v7 增加 IME 桥注入回向（US5/T024），
 * v8 增加修饰键直接同步（焦点/失焦复位卡键，P2 终端批），
 * v9 增加系统打开桥（P3 系统集成批：链接/文件/定位 → openLink/startAbility），
 * v10 增加拖放桥注入（P4-B：ArkTS 通用拖放事件 → UDMF 解析 → hover/leave/drop）。
 * 启动时序（napi_init.cpp / xcomp.cpp）：
 *   1. winc_ohos_set_env("HOME", context.filesDir)
 *   2. winc_ohos_set_present_fn(winc_ohos_present_frame)   // xcomp.cpp 实现
 *   3. winc_ohos_set_startup_folder(recent)                // 可选（T016，dataPreferences）
 *   4. winc_ohos_attach_window(nativeWindow, w, h, scale)  // surface 就绪后随时可调
 *   5. winc_ohos_start_app()
 * 事件循环启动前的注入一律缓冲（winit OHOS 后端全局队列）。
 *
 * 修饰键位掩码（与 winit::platform::ohos 一致）：
 *   MODIFIER_CTRL=1  MODIFIER_SHIFT=2  MODIFIER_ALT=4  MODIFIER_SUPER=8
 */
#ifndef RENDER_BRIDGE_H
#define RENDER_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* C ABI 握手版本，桥接层启动时校验 */
uint32_t winc_ohos_version(void);

/* 环境变量（start_app 之前调用，如 HOME = filesDir） */
int32_t winc_ohos_set_env(const char *name, const char *value);

/* app 生命周期：0 = 运行中/已启动；1 = 线程已结束；2 = 派生失败 */
int32_t winc_ohos_start_app(void);
uint32_t winc_ohos_app_running(void);

/*
 * 整帧呈现回调注册（Rust -> C++）。回调实现（xcomp.cpp winc_ohos_present_frame）：
 *   pixels: cpui-render 快照，0xAARRGGBB，内存字节序 [R,G,B,A]，紧凑行距（stride == width）
 *   width/height: 物理像素
 *   返回 0 = 已上屏；非 0 = 无空闲缓冲/表面失效（Rust 侧按未画成帧重试）
 * 转换注意：OHNativeWindow RGBX_8888 缓冲需 R/B 通道互换并按 RequestBuffer 的
 * stride 逐行写入（P0 M6 真机验证过的转换式）。
 */
int32_t winc_ohos_set_present_fn(int32_t (*present)(const uint32_t *pixels, uint32_t width, uint32_t height));

/* surface / 窗口生命周期 */
int32_t winc_ohos_attach_window(void *native_window, uint32_t width, uint32_t height, double scale);
int32_t winc_ohos_detach_window(void);
int32_t winc_ohos_surface_changed(uint32_t width, uint32_t height);
int32_t winc_ohos_scale_changed(double scale);
int32_t winc_ohos_focused(uint32_t focused);
int32_t winc_ohos_close_requested(void);

/*
 * 键盘事件：keycode 为 OH_NativeXComponent_KeyCode 原值；modifiers 为位掩码
 * （C++ 侧自跟踪——GetKeyEventModifierKeyStates 位布局无公开文档；capslock 来自
 * GetKeyEventCapsLockState）。repeat 由按键时间间隔推断（无原生 repeat API）。
 */
int32_t winc_ohos_key_event(int32_t keycode, uint32_t pressed, uint32_t repeat,
                            uint32_t modifiers, uint32_t capslock);

/*
 * 修饰键直接同步（无伴随输入事件）：C++ 焦点/失焦回调清掉自跟踪修饰键位时调用，
 * 应用侧立即收到 ModifiersChanged(空)，避免修饰键抬起事件被焦点切换吞掉后
 * 永久卡住（stuck-modifier 缺陷，P2 终端批真机证据 2026-12-10）。
 */
int32_t winc_ohos_modifiers_reset(void);

/* 指针事件（物理像素，窗口相对坐标）；button 为 MouseEventButton 位值
 * （LEFT=0x01 RIGHT=0x02 MIDDLE=0x04 BACK=0x08 FORWARD=0x10） */
int32_t winc_ohos_cursor_moved(double x, double y, uint32_t modifiers);
int32_t winc_ohos_mouse_input(uint32_t button, uint32_t pressed, uint32_t modifiers);
int32_t winc_ohos_mouse_wheel(double notches, uint32_t modifiers);

/* 触摸：phase 0..=3 = Started/Moved/Ended/Cancelled；force 为归一化压力（<0 无信息） */
int32_t winc_ohos_touch(uint32_t phase, double x, double y, uint64_t id, float force);

/*
 * 拖放桥注入（P4-B，ArkTS 通用拖放事件桥：Index.ets onDragEnter/Move/Leave/
 * onDrop 解析 UDMF 后经 NAPI 转发；native Node-API 路线真机实证不可行——
 * registerNodeEvent 对 ArkTS 声明节点返回 106103）。
 * 坐标为物理像素窗口相对坐标（ArkTS 侧 vp 已乘 density）。
 * drag_hover：合成 CursorMoved（拖拽期间系统停发真实鼠标事件，持续刷新
 *   winc-app pointer.mouse——ohos drop_point() 回退数据源）+ HoveredFile
 *   （开启 file_drop 60Hz 落点跟踪）。
 * drag_leave：HoveredFileCancelled（接收方无 onDragEnd，leave 兼作取消）。
 * drag_drop：先合成 CursorMoved（松手坐标先进 pointer.mouse，逐 path 的
 *   DroppedFile 落点精确）再逐 path 发 DroppedFile（上游多文件多次发语义）；
 *   paths 为真实路径数组（count 条 UTF-8 NUL 结尾，fileUri.FileUri 反解）。
 */
int32_t winc_ohos_drag_hover(double x, double y);
int32_t winc_ohos_drag_leave(void);
int32_t winc_ohos_drag_drop(double x, double y, const char *const *paths, uint32_t count);

/* IME 查询（IME 桥轮询/一次性消费，光标区为窗口相对物理像素 x/y/w/h） */
uint32_t winc_ohos_ime_allowed(void);
uint32_t winc_ohos_take_ime_cursor_area(double *out_area);

/*
 * IME 注入回向（US5/T024，框架通道 InputMethodController on('insertText')/
 * on('deleteLeft')/on('sendFunctionKey') → NAPI → 此处 → winit Ime::Commit /
 * 合成 BACKSPACE 键对 / 合成 ENTER 键对）。
 * ime_commit：text 为 UTF-8 NUL 结尾；返回 1 = 已注入，0 = 空指针/非 UTF-8。
 * ime_delete_left：count 为退格字符数（>32 截断）。
 * ime_enter（T027）：框架吞掉硬件回车转投 sendFunctionKey；合成 ENTER（2054）
 * 键对回注。
 */
uint32_t winc_ohos_ime_commit(const char *text);
uint32_t winc_ohos_ime_delete_left(uint32_t count);
uint32_t winc_ohos_ime_enter(void);

/*
 * 文件面板通道（US2/T015，ArkTS 轮询取请求 → DocumentViewPicker → 结果回投）。
 * 请求由 winc-app App::pick 的 ohos 分支入槽（winc_app::ohos）；结果经发起窗口
 * 的代理回投 UserEvent::Picked/PickFailed，下游 on_picked 与其他平台零差别。
 *
 * take_pick_request（建议 ~300ms 轮询；出参无效时不取请求，请求保留在槽内）：
 *   out_panel: 0=选文件 1=选目录 2=保存
 *   out_name:  保存面板的建议文件名（UTF-8 NUL 结尾，可为空串）
 *   返回 1 = 有请求（出参已填好）；0 = 无待处理请求/参数为空
 *
 * pick_result：path 为选中的真实路径（fileUri.FileUri(uri).path），
 *   NULL/空串表示用户取消；重复回投/无对应请求时静默丢弃。
 * pick_failed：Picker 异常/无法弹出的降级路径（带原因）。
 *
 * set_startup_folder（T016）：dataPreferences 记录的最近授权工作区，
 * start_app 之前调用；winc-app 无原生现场时兜底打开。NULL/空串表示无。
 */
uint32_t winc_ohos_take_pick_request(uint32_t *out_panel, char *out_name, size_t out_name_len);
int32_t winc_ohos_pick_result(const char *path);
int32_t winc_ohos_pick_failed(const char *message);
int32_t winc_ohos_set_startup_folder(const char *path);

/*
 * 系统打开桥（P3 系统集成批，ArkTS ~300ms 轮询，一次一条，取出即消费）。
 * 请求由 winc-app system.rs 四个打开入口（open_url/open_with_default_app/
 * open_in_browser/reveal_in_file_manager）的 ohos 分支入队（winc_app::ohos，
 * 容量 16 丢最旧）；入队即 Ok，真实成败由 ArkTS 侧承接。
 *
 * take_open_request（出参无效时不消费）：
 *   out_kind:   0=链接（http/https/mailto → openLink/默认应用）
 *               1=文件（startAbility viewData 用默认应用打开）
 *               2=定位（文件管理器中显示；out_target 为原文件路径，父目录由 ArkTS 推导）
 *   out_target: UTF-8 NUL 结尾的目标（URL 或本地路径）
 *   返回 1 = 有请求（出参已填好）；0 = 无待处理请求/参数为空
 */
uint32_t winc_ohos_take_open_request(uint32_t *out_kind, char *out_target, size_t out_target_len);

#ifdef __cplusplus
}
#endif

#endif /* RENDER_BRIDGE_H */
