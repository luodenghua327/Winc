/*
 * render_bridge.h — C++ 桥接层与 libwinc_ohos.so 之间的 C ABI 声明。
 * 与 winc-ohos/src/lib.rs 中 #[no_mangle] pub extern "C" 函数一一对应，
 * 增删接口时两侧必须同步修改。
 */
#ifndef RENDER_BRIDGE_H
#define RENDER_BRIDGE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* C ABI 握手版本，桥接层启动时校验 */
uint32_t winc_ohos_version(void);

/*
 * 用动画渐变填充 w*h 的像素缓冲。
 * - strideBytes: 行距（字节），逐行填充时跳过填充
 * - 像素格式 0x00RRGGBB，对应 NATIVEBUFFER_PIXEL_FMT_RGBX_8888
 * - pixels 由 OHNativeWindow buffer 映射地址提供
 */
void winc_ohos_render_rgba(uint32_t width, uint32_t height, uint32_t strideBytes, uint32_t *pixels);

/*
 * M6：cpui-render fork 离屏渲染一帧文本（代码编辑器样式 + 闪烁光标），blit 到像素缓冲。
 * - 参数含义同 winc_ohos_render_rgba
 * - 返回 1 = 渲染成功；0 = 初始化失败（如字体缺失），调用方回退渐变
 */
uint32_t winc_ohos_render_text(uint32_t width, uint32_t height, uint32_t strideBytes, uint32_t *pixels);

/* 事件入口：phase/action/button 为 OH_NativeXComponent 枚举原值，返回累计事件数 */
uint32_t winc_ohos_on_touch(uint32_t phase, float x, float y);
uint32_t winc_ohos_on_mouse(uint32_t action, uint32_t button, float x, float y);

/* 统计（供 ArkTS 面板轮询显示） */
uint64_t winc_ohos_frame_count(void);
uint32_t winc_ohos_touch_count(void);
uint32_t winc_ohos_mouse_count(void);
void winc_ohos_reset_stats(void);

/*
 * M5 文件授权实测：对授权目录执行 stat/遍历/读写/mmap/inotify 探测。
 * - path: UTF-8 授权目录真实路径（来自 DocumentViewPicker + persistPermission）
 * - outReport/outReportSize: JSON 报告出参缓冲（NUL 结尾）
 * - 返回拷贝字节数；参数异常或缓冲不足返回 0
 */
uint32_t winc_ohos_fs_probe(const char *path, char *outReport, uint32_t outReportSize);

/*
 * M8-1 随包 ELF exec 实测：对已拷入应用沙箱的静态 ELF 设 0700 后尝试 execve。
 * - elfPath: ELF 在应用沙箱内的绝对路径（ArkTS 侧从 rawfile 拷出后传入）
 * - outReport/outReportSize: JSON 报告出参缓冲（NUL 结尾）
 * - 返回拷贝字节数；参数异常或缓冲不足返回 0
 */
uint32_t winc_ohos_exec_probe(const char *elfPath, char *outReport, uint32_t outReportSize);

/*
 * M8-2 walk 规模复测：在 baseDir 下合成深度 8、约 520 文件的目录树，
 * 复用 M5 walk 的 cap 逻辑统计，随后清理。baseDir 为应用私有目录（无需授权）。
 * - outReport/outReportSize: JSON 报告出参缓冲（NUL 结尾）
 * - 返回拷贝字节数；参数异常或缓冲不足返回 0
 */
uint32_t winc_ohos_walk_scale_probe(const char *baseDir, char *outReport, uint32_t outReportSize);

#ifdef __cplusplus
}
#endif

#endif /* RENDER_BRIDGE_H */
