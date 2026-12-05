/*
 * xcomp.h — OH_NativeXComponent 回调注册、整帧呈现入口。
 * 实现见 xcomp.cpp；由 napi_init.cpp 在模块 Init / startApp 时调用。
 */
#ifndef XCOMP_H
#define XCOMP_H

#include "ace/xcomponent/native_interface_xcomponent.h"

/* 注册 surface 生命周期 / 键盘 / 鼠标 / 滚轮 / 触摸回调（幂等，仅应调用一次） */
void WincRegisterXComponent(OH_NativeXComponent *nativeXComponent);

/*
 * 整帧呈现回调（render_bridge.h v6）：把 cpui-render 快照（0xAARRGGBB，
 * u32 位序 A<<24|R<<16|G<<8|B，紧凑行距）转换进 OHNativeWindow RGBX_8888
 * 缓冲（内存字节序 [R,G,B,X]，按 RequestBuffer stride）并提交。
 * 返回 0 = 已上屏；非 0 = 无窗口/无缓冲/映射失败（Rust 侧重试）。
 * 由 winc-app 线程（Rust）经注册回调调用，线程安全。
 */
extern "C" int32_t WincPresentFrame(const uint32_t *pixels, uint32_t width, uint32_t height);

/* 缩放系数（display.densityPixels，NAPI startApp 设置；鼠标 vp 坐标 × scale = 物理像素） */
void WincSetScale(double scale);

#endif /* XCOMP_H */
