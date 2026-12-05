/*
 * xcomp.h — OH_NativeXComponent 注册、渲染线程管理入口。
 * 实现见 xcomp.cpp；由 napi_init.cpp 在模块 Init 时调用。
 */
#ifndef XCOMP_H
#define XCOMP_H

#include "ace/xcomponent/native_interface_xcomponent.h"

/* 注册 surface 生命周期 / 触摸 / 鼠标回调（幂等，仅应调用一次） */
void WincRegisterXComponent(OH_NativeXComponent *nativeXComponent);

/* 渲染线程手动控制（ArkTS 面板 startRender/stopRender 背后实现） */
void WincSetRenderPaused(bool paused);
bool WincIsRenderThreadRunning();

#endif /* XCOMP_H */
