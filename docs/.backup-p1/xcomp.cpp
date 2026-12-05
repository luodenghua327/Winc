/*
 * xcomp.cpp — XComponent surface 生命周期、OHNativeWindow 渲染线程、事件转发。
 *
 * 渲染循环（P0 M3，CPU 路径）：
 *   request buffer -> BufferHandle 拿 virAddr/stride -> Rust 填渐变 -> flush
 * 每帧统计帧间隔，每 120 帧输出一次 avg/min/max（hilog tag: winc.p0）。
 * M6 起本文件的"Rust 填渐变"将被 cpui-render 离屏快照 memcpy 替换。
 */
#include "xcomp.h"
#include "render_bridge.h"

#include <ace/xcomponent/native_interface_xcomponent.h>
#include <hilog/log.h>
#include <native_buffer/buffer_common.h>
#include <native_buffer/native_buffer.h>
#include <native_window/external_window.h>

#include <atomic>
#include <chrono>
#include <mutex>
#include <thread>

#undef LOG_DOMAIN
#undef LOG_TAG
#define LOG_DOMAIN 0x0057
#define LOG_TAG "winc.p0"

namespace {

/*
 * buffer 映射缓存：API 26 起 BufferHandle.virAddr 不预映射，
 * 需 OH_NativeBuffer_FromNativeWindowBuffer + Map 获得 CPU 可写地址。
 * buffer 队列循环复用（通常 3~4 块），映射一次后复用，surface 销毁时统一 Unmap。
 */
struct MappedBuffer {
    OHNativeWindowBuffer *key = nullptr;
    OH_NativeBuffer *nativeBuffer = nullptr;
    void *virAddr = nullptr;
    int32_t width = 0;
    int32_t height = 0;
    int32_t strideBytes = 0;
};
constexpr int MAX_MAPPED = 8;
MappedBuffer g_mapped[MAX_MAPPED];
// surface 变化（全屏切换等）导致 buffer 队列重建时，置位由渲染线程在帧开头统一失效缓存，
// 避免跨线程并发 unmap；缓存条目另持 Reference，重建窗口内旧映射保持有效不崩溃
std::atomic<bool> g_surfaceDirty{false};

/* 找到或新映射一块 window buffer；失败返回 nullptr */
MappedBuffer *FindOrMapBuffer(OHNativeWindowBuffer *key)
{
    for (int i = 0; i < MAX_MAPPED; i++) {
        if (g_mapped[i].key == key && g_mapped[i].virAddr != nullptr) {
            return &g_mapped[i];
        }
    }
    OH_NativeBuffer *nativeBuffer = nullptr;
    if (OH_NativeBuffer_FromNativeWindowBuffer(key, &nativeBuffer) != 0 || nativeBuffer == nullptr) {
        OH_LOG_WARN(LOG_APP, "FromNativeWindowBuffer failed");
        return nullptr;
    }
    void *virAddr = nullptr;
    if (OH_NativeBuffer_Map(nativeBuffer, &virAddr) != 0 || virAddr == nullptr) {
        OH_LOG_WARN(LOG_APP, "OH_NativeBuffer_Map failed");
        return nullptr;
    }
    // 持引用：即使 buffer 被队列 detach/释放，映射在本进程内也保持有效（防 SIGSEGV）
    if (OH_NativeBuffer_Reference(nativeBuffer) != 0) {
        OH_LOG_WARN(LOG_APP, "OH_NativeBuffer_Reference failed");
        OH_NativeBuffer_Unmap(nativeBuffer);
        return nullptr;
    }
    OH_NativeBuffer_Config config = {};
    OH_NativeBuffer_GetConfig(nativeBuffer, &config);
    for (int i = 0; i < MAX_MAPPED; i++) {
        if (g_mapped[i].key == nullptr) {
            g_mapped[i] = {key, nativeBuffer, virAddr, config.width, config.height, config.stride};
            OH_LOG_INFO(LOG_APP, "buffer mapped idx=%{public}d %{public}d x %{public}d stride=%{public}d fmt=%{public}d",
                        i, config.width, config.height, config.stride, config.format);
            return &g_mapped[i];
        }
    }
    OH_LOG_WARN(LOG_APP, "mapped cache full");
    OH_NativeBuffer_Unmap(nativeBuffer);
    OH_NativeBuffer_Unreference(nativeBuffer);
    return nullptr;
}

void UnmapAllBuffers()
{
    for (int i = 0; i < MAX_MAPPED; i++) {
        if (g_mapped[i].key != nullptr) {
            OH_NativeBuffer_Unmap(g_mapped[i].nativeBuffer);
            OH_NativeBuffer_Unreference(g_mapped[i].nativeBuffer);
            g_mapped[i] = {};
        }
    }
}

struct RenderState {
    std::mutex mutex;
    OHNativeWindow *window = nullptr;
    std::thread thread;
    std::atomic<bool> running{false};
    std::atomic<bool> paused{false};
};

RenderState g_render;

void RenderLoop()
{
    OH_LOG_INFO(LOG_APP, "render loop enter");
    auto lastStat = std::chrono::steady_clock::now();
    double sumMs = 0.0;
    double minMs = 1e9;
    double maxMs = 0.0;
    uint32_t samples = 0;
    auto prevFrame = std::chrono::steady_clock::now();

    while (g_render.running.load(std::memory_order_relaxed)) {
        OHNativeWindow *window = nullptr;
        {
            std::lock_guard<std::mutex> lock(g_render.mutex);
            window = g_render.window;
        }
        if (window == nullptr || g_render.paused.load(std::memory_order_relaxed)) {
            std::this_thread::sleep_for(std::chrono::milliseconds(8));
            continue;
        }

        // surface 变化（全屏切换 → buffer 队列重建）后，在渲染线程内统一失效映射缓存，
        // 防止旧 key 地址被新 buffer 复用造成缓存假命中
        if (g_surfaceDirty.exchange(false, std::memory_order_acq_rel)) {
            OH_LOG_INFO(LOG_APP, "surface changed: invalidate buffer mappings");
            UnmapAllBuffers();
        }

        OHNativeWindowBuffer *buffer = nullptr;
        int fenceFd = -1;
        int32_t ret = OH_NativeWindow_NativeWindowRequestBuffer(window, &buffer, &fenceFd);
        if (ret != 0 || buffer == nullptr) {
            OH_LOG_WARN(LOG_APP, "request buffer failed ret=%{public}d", ret);
            std::this_thread::sleep_for(std::chrono::milliseconds(8));
            continue;
        }

        MappedBuffer *mapped = FindOrMapBuffer(buffer);
        if (mapped != nullptr && mapped->width > 0 && mapped->height > 0) {
            // M6：cpui-render 离屏文本渲染；初始化失败（字体缺失等）回退 M3 渐变
            uint32_t rendered = winc_ohos_render_text(
                static_cast<uint32_t>(mapped->width), static_cast<uint32_t>(mapped->height),
                static_cast<uint32_t>(mapped->strideBytes),
                static_cast<uint32_t *>(mapped->virAddr));
            if (rendered != 1) {
                winc_ohos_render_rgba(static_cast<uint32_t>(mapped->width),
                                      static_cast<uint32_t>(mapped->height),
                                      static_cast<uint32_t>(mapped->strideBytes),
                                      static_cast<uint32_t *>(mapped->virAddr));
            }
        } else {
            OH_LOG_WARN(LOG_APP, "buffer map/fill skipped (mapped=%{public}p)", static_cast<void *>(mapped));
        }

        // 全幅脏区提交；fenceFd 由系统关闭
        Region region{nullptr, 0};
        OH_NativeWindow_NativeWindowFlushBuffer(window, buffer, fenceFd, region);

        // 帧间隔统计：每 120 帧输出 avg/min/max
        auto now = std::chrono::steady_clock::now();
        double ms = std::chrono::duration<double, std::milli>(now - prevFrame).count();
        prevFrame = now;
        sumMs += ms;
        if (ms < minMs) {
            minMs = ms;
        }
        if (ms > maxMs) {
            maxMs = ms;
        }
        samples++;
        if (now - lastStat >= std::chrono::seconds(2) && samples > 0) {
            OH_LOG_INFO(LOG_APP,
                        "frame stats: n=%{public}u avg=%{public}.2fms min=%{public}.2fms max=%{public}.2fms "
                        "(~%{public}.1ffps) rustFrames=%{public}llu",
                        samples, sumMs / samples, minMs, maxMs, 1000.0 * samples / sumMs,
                        static_cast<unsigned long long>(winc_ohos_frame_count()));
            lastStat = now;
            sumMs = 0.0;
            minMs = 1e9;
            maxMs = 0.0;
            samples = 0;
        }

        // ~60fps 步调（buffer 队列满时 request 亦会背压）
        std::this_thread::sleep_for(std::chrono::milliseconds(16));
    }
    OH_LOG_INFO(LOG_APP, "render loop exit");
}

void StartRenderThread()
{
    if (g_render.running.exchange(true)) {
        return;
    }
    g_render.thread = std::thread(RenderLoop);
}

void StopRenderThread()
{
    if (!g_render.running.exchange(false)) {
        return;
    }
    if (g_render.thread.joinable()) {
        g_render.thread.join();
    }
}

void OnSurfaceCreatedCB(OH_NativeXComponent *component, void *window)
{
    char id[OH_XCOMPONENT_ID_LEN_MAX + 1] = {0};
    uint64_t idSize = 0;
    OH_NativeXComponent_GetXComponentId(component, id, &idSize);

    OHNativeWindow *nw = static_cast<OHNativeWindow *>(window);
    // 显式 RGBX_8888：默认可能为 RGBA_8888，其 alpha 通道会把 0x00RRGGBB 渲成透明
    int32_t fmt = static_cast<int32_t>(NATIVEBUFFER_PIXEL_FMT_RGBX_8888);
    int32_t ret = OH_NativeWindow_NativeWindowHandleOpt(nw, SET_FORMAT, fmt);
    OH_LOG_INFO(LOG_APP, "surface created id=%{public}s setFormat(RGBX_8888) ret=%{public}d", id, ret);

    {
        std::lock_guard<std::mutex> lock(g_render.mutex);
        g_render.window = nw;
    }
    StartRenderThread();
}

void OnSurfaceChangedCB(OH_NativeXComponent *component, void *window)
{
    uint64_t width = 0;
    uint64_t height = 0;
    if (OH_NativeXComponent_GetXComponentSize(component, window, &width, &height) == 0) {
        OH_LOG_INFO(LOG_APP, "surface changed %{public}llu x %{public}llu",
                    static_cast<unsigned long long>(width), static_cast<unsigned long long>(height));
    }
    // 队列可能重建：置脏标志，渲染线程帧开头统一 unmap（此前只打日志 → 全屏后旧映射失效 SIGSEGV）
    g_surfaceDirty.store(true, std::memory_order_release);
}

void OnSurfaceDestroyedCB(OH_NativeXComponent *component, void *window)
{
    OH_LOG_INFO(LOG_APP, "surface destroyed");
    {
        std::lock_guard<std::mutex> lock(g_render.mutex);
        g_render.window = nullptr;
    }
    StopRenderThread();
    UnmapAllBuffers();
}

const char *TouchPhaseName(OH_NativeXComponent_TouchEventType type)
{
    switch (type) {
        case OH_NATIVEXCOMPONENT_DOWN:
            return "DOWN";
        case OH_NATIVEXCOMPONENT_UP:
            return "UP";
        case OH_NATIVEXCOMPONENT_MOVE:
            return "MOVE";
        case OH_NATIVEXCOMPONENT_CANCEL:
            return "CANCEL";
        default:
            return "UNKNOWN";
    }
}

void DispatchTouchEventCB(OH_NativeXComponent *component, void *window)
{
    OH_NativeXComponent_TouchEvent event;
    if (OH_NativeXComponent_GetTouchEvent(component, window, &event) != 0) {
        return;
    }
    uint32_t total = winc_ohos_on_touch(static_cast<uint32_t>(event.type), event.x, event.y);
    if (event.type != OH_NATIVEXCOMPONENT_MOVE) { // MOVE 刷屏，仅记关键相位
        OH_LOG_INFO(LOG_APP, "touch %{public}s (%{public}.1f,%{public}.1f) points=%{public}u total=%{public}u",
                    TouchPhaseName(event.type), event.x, event.y, event.numPoints, total);
    }
}

void DispatchMouseEventCB(OH_NativeXComponent *component, void *window)
{
    OH_NativeXComponent_MouseEvent event;
    if (OH_NativeXComponent_GetMouseEvent(component, window, &event) != 0) {
        return;
    }
    uint32_t total = winc_ohos_on_mouse(static_cast<uint32_t>(event.action),
                                        static_cast<uint32_t>(event.button), event.x, event.y);
    if (event.action == OH_NATIVEXCOMPONENT_MOUSE_NONE) {
        return; // 纯移动的 NONE 事件只计数，不打日志
    }
    OH_LOG_INFO(LOG_APP, "mouse action=%{public}d button=0x%{public}x (%{public}.1f,%{public}.1f) total=%{public}u",
                static_cast<int>(event.action), static_cast<int>(event.button), event.x, event.y, total);
}

void DispatchHoverEventCB(OH_NativeXComponent *component, bool isHover)
{
    OH_LOG_INFO(LOG_APP, "hover %{public}d", static_cast<int>(isHover));
}

} // namespace

void WincRegisterXComponent(OH_NativeXComponent *nativeXComponent)
{
    if (nativeXComponent == nullptr) {
        return;
    }
    static OH_NativeXComponent_Callback surfaceCallback;
    surfaceCallback.OnSurfaceCreated = OnSurfaceCreatedCB;
    surfaceCallback.OnSurfaceChanged = OnSurfaceChangedCB;
    surfaceCallback.OnSurfaceDestroyed = OnSurfaceDestroyedCB;
    surfaceCallback.DispatchTouchEvent = DispatchTouchEventCB;
    int32_t ret = OH_NativeXComponent_RegisterCallback(nativeXComponent, &surfaceCallback);
    OH_LOG_INFO(LOG_APP, "register surface/touch callback ret=%{public}d", ret);

    static OH_NativeXComponent_MouseEvent_Callback mouseCallback;
    mouseCallback.DispatchMouseEvent = DispatchMouseEventCB;
    mouseCallback.DispatchHoverEvent = DispatchHoverEventCB;
    ret = OH_NativeXComponent_RegisterMouseEventCallback(nativeXComponent, &mouseCallback);
    OH_LOG_INFO(LOG_APP, "register mouse callback ret=%{public}d", ret);
}

void WincSetRenderPaused(bool paused)
{
    g_render.paused.store(paused, std::memory_order_relaxed);
    OH_LOG_INFO(LOG_APP, "render %{public}s", paused ? "paused" : "resumed");
}

bool WincIsRenderThreadRunning()
{
    return g_render.running.load(std::memory_order_relaxed);
}
