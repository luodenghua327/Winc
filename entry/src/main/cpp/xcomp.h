/*
 * xcomp.h — OH_NativeXComponent 回调注册、实例槽表、整帧呈现入口。
 * 实现见 xcomp.cpp；由 napi_init.cpp 在模块 Init / startApp 时调用。
 *
 * P4-A multiton（ABI v11）：每个注册进来的 OH_NativeXComponent 分配一个
 * 实例槽（WINC_MAX_SLOTS 上限，component 指针即路由键）；surface/输入/呈现
 * 状态全部按槽位隔离。槽位释放在 ArkTS onDestroy 显式调用（WincReleaseSlot，
 * napi releaseSlot）。
 *
 * Step 3 槽位契约（claim → bind → release）：EntryAbility onCreate 先
 * WincClaimSlot 预占槽号 N（LocalStorage 传给页面），页面 XComponent id 携带
 * 同槽号（`winc_surface_<N>`），WincRegisterXComponent 按 id 绑定该槽；
 * onDestroy WincReleaseSlot 清 component 与 claimed 归还槽位。
 */
#ifndef XCOMP_H
#define XCOMP_H

#include <stdint.h>

#include "ace/xcomponent/native_interface_xcomponent.h"

/* 实例槽上限（与 winc-ohos 侧 MAX_SLOTS 一致；超限实例拒绝注册，仅日志） */
#define WINC_MAX_SLOTS 8

/*
 * 预占一个实例槽（P4-A Step 3：EntryAbility onCreate 调用，napi claimSlot）。
 * 只置 claimed 标记不绑组件——真正绑定路由键在 WincRegisterXComponent（页面
 * XComponent id `winc_surface_<N>` 携带同槽号）。返回预占的槽位号；
 * 表满返回 WINC_MAX_SLOTS（napi 侧转 -1，页面渲染上限提示）。
 */
uint32_t WincClaimSlot(void);

/*
 * 注册 surface 生命周期 / 键盘 / 鼠标 / 滚轮 / 触摸回调并分配实例槽。
 * 每个 OH_NativeXComponent 调用一次（multiton：每实例各调一次）。
 * XComponent id 可解析出槽号（`winc_surface_<N>`）时绑定该槽（槽位契约权威，
 * 不论 claimed）；id 不可解析回退首个空闲未预占槽（旧契约兼容）。
 * 返回绑定的槽位号；表满（或 id 指定槽已被其它组件占用）返回
 * WINC_MAX_SLOTS（未注册回调）。
 */
uint32_t WincRegisterXComponent(OH_NativeXComponent *nativeXComponent);

/*
 * 显式释放实例槽（ArkTS onDestroy 调用；napi releaseSlot）。
 * 清路由键与该槽 surface/输入状态；重复释放静默成功。
 * 返回 0 = 已释放/本就空闲；1 = slot 越界。
 */
uint32_t WincReleaseSlot(uint32_t slot);

/*
 * 整帧呈现回调（render_bridge.h v11）：把 cpui-render 快照（0xAARRGGBB，
 * u32 位序 A<<24|R<<16|G<<8|B，紧凑行距）转换进槽位 `slot` 对应的
 * OHNativeWindow RGBX_8888 缓冲（内存字节序 [R,G,B,X]，按 RequestBuffer stride）
 * 并提交。返回 0 = 已上屏；非 0 = 无窗口/无缓冲/映射失败（Rust 侧重试）。
 * 由 winc-app 线程（Rust）经注册回调调用，线程安全。
 */
extern "C" int32_t WincPresentFrame(uint32_t slot, const uint32_t *pixels, uint32_t width,
                                    uint32_t height);

/*
 * 设置槽位的缩放系数（display.densityPixels，NAPI startApp 设置；
 * 鼠标 vp 坐标 × scale = 物理像素）。scale <= 0 忽略。
 */
void WincSetScale(uint32_t slot, double scale);

#endif /* XCOMP_H */
