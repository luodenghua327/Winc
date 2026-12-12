/*
 * xcomp.cpp — XComponent surface 生命周期、实例槽表、输入事件捕获、整帧呈现。
 *
 * P0 的 C++ 渲染线程已移除：帧节奏由 Rust 侧 winc-app 事件循环驱动，
 * draw() 经呈现回调（WincPresentFrame）把快照交回本文件上屏。
 *
 * P4-A multiton（ABI v11）：每个 OH_NativeXComponent 分配一个实例槽
 * （[0, WINC_MAX_SLOTS)，component 指针即路由键——探针批真机实证
 * GetXComponentId 跨实例不唯一，不能作路由键，仅用于槽号解析）。
 * surface/缓冲映射/修饰键自跟踪/鼠标按键/呈现计数全部按槽位隔离。
 *
 * Step 3 槽位契约（claim → bind → release）：EntryAbility onCreate 先
 * WincClaimSlot 预占槽号 N（ArkTS LocalStorage 传给页面），页面 XComponent
 * id 携带同槽号（`winc_surface_<N>`），WincRegisterXComponent 解析 id 绑定
 * 该槽（claimed 与否都绑——id 是页面侧槽位契约的权威表达，claim 只是提前
 * 锁定编号防并发抢占）；onDestroy WincReleaseSlot 清 component 与 claimed
 * 归还槽位。表满时新实例拒绝注册（仅日志，不崩溃）。
 *
 * 输入链：OH_NativeXComponent 原生回调（键盘/鼠标/触摸/滚轮）→ 槽位路由 →
 * render_bridge.h v11 C ABI（slot 首参）→ winit OHOS 后端全局事件队列 →
 * winc-app 事件循环。修饰键位掩码由本文件按槽自跟踪
 * （GetKeyEventModifierKeyStates 位布局无公开文档）。
 */
#include "xcomp.h"
#include "render_bridge.h"

#include <ace/xcomponent/native_interface_xcomponent.h>
#include <arkui/ui_input_event.h>
#include <hilog/log.h>
#include <native_buffer/buffer_common.h>
#include <native_buffer/native_buffer.h>
#include <native_window/external_window.h>

#include <unistd.h>

#include <atomic>
#include <cstdlib>
#include <cstring>
#include <mutex>

#undef LOG_DOMAIN
#undef LOG_TAG
#define LOG_DOMAIN 0x0057
#define LOG_TAG "winc.p1"

namespace {

/* 修饰键位掩码（与 winit::platform::ohos 一致，见 render_bridge.h） */
constexpr uint32_t WINC_MOD_CTRL = 1;
constexpr uint32_t WINC_MOD_SHIFT = 2;
constexpr uint32_t WINC_MOD_ALT = 4;
constexpr uint32_t WINC_MOD_SUPER = 8;

/* XComponent id 槽号前缀（Index.ets：`winc_surface_${slot}`，槽位契约载体） */
constexpr char WINC_SURFACE_ID_PREFIX[] = "winc_surface_";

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

/*
 * 实例槽（P4-A multiton）：一个注册进来的 OH_NativeXComponent 一份。
 * 路由键 component 由 g_slotMutex 保护；呈现/surface 状态（window/mapped）由
 * 每槽 mutex 保护（继承 12-06 退出崩溃修复的全程持锁纪律：销毁回调阻塞至
 * in-flight 帧完成才清缓存）；输入状态用原子量（高频回调间免锁）。
 */
struct InstanceSlot {
    /* 路由键（g_slotMutex 保护）；空闲槽为 nullptr */
    OH_NativeXComponent *component = nullptr;
    /* 预占标记（g_slotMutex 保护）：claimSlot 置位（页面加载前锁定槽号），
     * register 绑定组件时维持，releaseSlot 清零归还。仅 claimed 未绑定时
     * 槽对 claimSlot 不可见（防两个 UIAbility 抢同号），对注册 id 绑定可见。 */
    bool claimed = false;
    /* 呈现互斥（每槽独立，互不阻塞） */
    std::mutex mutex;
    /* surface 窗口（mutex 保护） */
    OHNativeWindow *window = nullptr;
    /* buffer 映射缓存（mutex 保护） */
    MappedBuffer mapped[MAX_MAPPED] = {};
    /* surface 变化（全屏切换等）导致 buffer 队列重建时置位，下一次呈现统一失效缓存 */
    std::atomic<bool> surfaceDirty{false};
    /* 缩放系数（display.densityPixels，startApp 设置） */
    std::atomic<double> scale{1.0};
    /* 修饰键自跟踪位掩码 */
    std::atomic<uint32_t> modifiers{0};
    /* GetKeyEventModifierKeyStates 活性标记：报告过非零值后自愈守卫才启用 */
    std::atomic<bool> modifierRawLive{false};
    /* 当前按住的鼠标键位掩码（OH_NATIVEXCOMPONENT_*_BUTTON 布局） */
    std::atomic<uint32_t> mouseButtons{0};
    std::atomic<uint64_t> presentCount{0};
    std::atomic<uint64_t> presentFail{0};
    /* 限流日志计数（mouse move / 合成触摸丢弃） */
    std::atomic<uint64_t> moveCount{0};
    std::atomic<uint64_t> droppedTouch{0};
};

InstanceSlot g_slots[WINC_MAX_SLOTS];
/* 槽位分配/释放/路由查找互斥（短临界区，高频回调可承受） */
std::mutex g_slotMutex;
/* 未路由回调（槽已释放/表满后仍收到事件）限流日志计数 */
std::atomic<uint64_t> g_orphanCb{0};

/* 槽下标 → 槽指针；越界返回 nullptr */
InstanceSlot *SlotAt(uint32_t index)
{
    return index < WINC_MAX_SLOTS ? &g_slots[index] : nullptr;
}

/*
 * component → 槽下标（路由）。g_slotMutex 下扫描；未注册返回 WINC_MAX_SLOTS。
 * 槽已释放（ArkTS onDestroy）后到达的迟发回调在此处落空，安全返回。
 */
uint32_t SlotIndexOf(const OH_NativeXComponent *component)
{
    std::lock_guard<std::mutex> lock(g_slotMutex);
    for (uint32_t i = 0; i < WINC_MAX_SLOTS; i++) {
        if (g_slots[i].component != nullptr && g_slots[i].component == component) {
            return i;
        }
    }
    return WINC_MAX_SLOTS;
}

/* 未路由回调统一限流日志 */
void LogOrphanCallback(const char *what)
{
    const uint64_t n = g_orphanCb.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n <= 5 || n % 120 == 0) {
        OH_LOG_WARN(LOG_APP, "orphan callback %{public}s #%{public}llu (slot released/table full)",
                    what, static_cast<unsigned long long>(n));
    }
}

/* 找到或新映射一块 window buffer；失败返回 nullptr */
MappedBuffer *FindOrMapBuffer(InstanceSlot *slot, OHNativeWindowBuffer *key)
{
    for (int i = 0; i < MAX_MAPPED; i++) {
        if (slot->mapped[i].key == key && slot->mapped[i].virAddr != nullptr) {
            return &slot->mapped[i];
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
        if (slot->mapped[i].key == nullptr) {
            slot->mapped[i] = {key, nativeBuffer, virAddr, config.width, config.height, config.stride};
            return &slot->mapped[i];
        }
    }
    OH_LOG_WARN(LOG_APP, "mapped cache full");
    OH_NativeBuffer_Unmap(nativeBuffer);
    OH_NativeBuffer_Unreference(nativeBuffer);
    return nullptr;
}

void UnmapAllBuffers(InstanceSlot *slot)
{
    for (int i = 0; i < MAX_MAPPED; i++) {
        if (slot->mapped[i].key != nullptr) {
            OH_NativeBuffer_Unmap(slot->mapped[i].nativeBuffer);
            OH_NativeBuffer_Unreference(slot->mapped[i].nativeBuffer);
            slot->mapped[i] = {};
        }
    }
}

// ---------------------------------------------------------------------------
// surface 生命周期
// ---------------------------------------------------------------------------

void OnSurfaceCreatedCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("surface-created");
        return;
    }
    /* P4-A 探针批实证：idSize 为容量语义（传 sizeof 才能取回 id；传 0 恒空串）。
     * Step 3 起 id 携带槽号（`winc_surface_<N>`）随槽唯一；此处仅日志（路由
     * 已由注册时的 id 解析绑定，不依赖此处取值）。 */
    char id[OH_XCOMPONENT_ID_LEN_MAX + 1] = {0};
    uint64_t idSize = sizeof(id);
    OH_NativeXComponent_GetXComponentId(component, id, &idSize);

    OHNativeWindow *nw = static_cast<OHNativeWindow *>(window);
    // 显式 RGBX_8888：默认可能为 RGBA_8888，其 alpha 通道会把不透明帧渲成透明
    int32_t fmt = static_cast<int32_t>(NATIVEBUFFER_PIXEL_FMT_RGBX_8888);
    int32_t ret = OH_NativeWindow_NativeWindowHandleOpt(nw, SET_FORMAT, fmt);

    uint64_t width = 0;
    uint64_t height = 0;
    OH_NativeXComponent_GetXComponentSize(component, window, &width, &height);

    {
        std::lock_guard<std::mutex> lock(slot->mutex);
        slot->window = nw;
    }
    slot->surfaceDirty.store(true, std::memory_order_release);
    winc_ohos_attach_window(slotIdx, nw, static_cast<uint32_t>(width), static_cast<uint32_t>(height),
                            slot->scale.load(std::memory_order_relaxed));
    OH_LOG_INFO(LOG_APP,
                "surface created slot=%{public}u id=%{public}s %{public}llux%{public}llu scale=%{public}.2f"
                " setFormat ret=%{public}d",
                slotIdx, id, static_cast<unsigned long long>(width),
                static_cast<unsigned long long>(height), slot->scale.load(std::memory_order_relaxed), ret);
}

void OnSurfaceChangedCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("surface-changed");
        return;
    }
    uint64_t width = 0;
    uint64_t height = 0;
    if (OH_NativeXComponent_GetXComponentSize(component, window, &width, &height) != 0) {
        return;
    }
    // 队列可能重建（全屏切换）：置脏标志，下一次呈现统一 unmap
    slot->surfaceDirty.store(true, std::memory_order_release);
    winc_ohos_surface_changed(slotIdx, static_cast<uint32_t>(width), static_cast<uint32_t>(height));
    OH_LOG_INFO(LOG_APP, "surface changed slot=%{public}u %{public}llux%{public}llu", slotIdx,
                static_cast<unsigned long long>(width), static_cast<unsigned long long>(height));
}

void OnSurfaceDestroyedCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("surface-destroyed");
        return;
    }
    {
        std::lock_guard<std::mutex> lock(slot->mutex);
        slot->window = nullptr;
        // unmap 必须在锁内：WincPresentFrame 全程持 slot->mutex（12-06 退出崩溃修复），
        // 销毁回调等到 in-flight 帧完成后才清缓存，杜绝 map/unmap 跨线程竞态
        UnmapAllBuffers(slot);
    }
    winc_ohos_detach_window(slotIdx);
    OH_LOG_INFO(LOG_APP, "surface destroyed slot=%{public}u (presents=%{public}llu fail=%{public}llu)",
                slotIdx, static_cast<unsigned long long>(slot->presentCount.load()),
                static_cast<unsigned long long>(slot->presentFail.load()));
}

// ---------------------------------------------------------------------------
// 键盘：自跟踪修饰键位掩码 + keycode 注入
// ---------------------------------------------------------------------------

void OnKeyEventCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("key");
        return;
    }
    OH_NativeXComponent_KeyEvent *keyEvent = nullptr;
    if (OH_NativeXComponent_GetKeyEvent(component, &keyEvent) != 0 || keyEvent == nullptr) {
        return;
    }
    OH_NativeXComponent_KeyAction action = OH_NATIVEXCOMPONENT_KEY_ACTION_UNKNOWN;
    OH_NativeXComponent_KeyCode code = KEY_UNKNOWN;
    OH_NativeXComponent_GetKeyEventAction(keyEvent, &action);
    OH_NativeXComponent_GetKeyEventCode(keyEvent, &code);

    const bool pressed = (action == OH_NATIVEXCOMPONENT_KEY_ACTION_DOWN);
    const bool released = (action == OH_NATIVEXCOMPONENT_KEY_ACTION_UP);
    if (!pressed && !released) {
        return;
    }

    /*
     * 修饰键自跟踪：GetKeyEventModifierKeyStates 位布局无公开文档，不作解码依据，
     * 但零值可靠（任何布局的零都是零）。P2 终端批（2026-12-10 真机证据
     * p2_term_hilog_20261210.log）：alt+f12 开面板时 alt 抬起事件被吞，ALT 位卡了
     * 整场会话 86 分钟，ctrl+c/ctrl+d/退格全被污染成 ESC 前缀序列。自愈守卫：
     * 该 API 报告过非零值（活性已证）后，非修饰键事件上报告零而自跟踪仍含修饰键
     * → 自跟踪已陈旧，复位。修饰键自身的事件不参与（自身按压期原始值可能滞后）。
     */
    uint64_t rawKeys = 0;
    const bool rawOk =
        OH_NativeXComponent_GetKeyEventModifierKeyStates(keyEvent, &rawKeys) == 0;
    if (rawOk && rawKeys != 0) {
        slot->modifierRawLive.store(true, std::memory_order_relaxed);
    }

    uint32_t bit = 0;
    switch (code) {
        case KEY_SHIFT_LEFT:
        case KEY_SHIFT_RIGHT:
            bit = WINC_MOD_SHIFT;
            break;
        case KEY_CTRL_LEFT:
        case KEY_CTRL_RIGHT:
            bit = WINC_MOD_CTRL;
            break;
        case KEY_ALT_LEFT:
        case KEY_ALT_RIGHT:
            bit = WINC_MOD_ALT;
            break;
        case KEY_META_LEFT:
        case KEY_META_RIGHT:
            bit = WINC_MOD_SUPER;
            break;
        default:
            break;
    }
    if (bit != 0) {
        uint32_t mods = slot->modifiers.load(std::memory_order_relaxed);
        mods = pressed ? (mods | bit) : (mods & ~bit);
        slot->modifiers.store(mods, std::memory_order_relaxed);
        OH_LOG_INFO(LOG_APP, "modifier slot=%{public}u keycode=%{public}d %{public}s mods=0x%{public}x",
                    slotIdx, static_cast<int>(code), pressed ? "down" : "up",
                    slot->modifiers.load(std::memory_order_relaxed));
    } else if (rawOk && slot->modifierRawLive.load(std::memory_order_relaxed) && rawKeys == 0 &&
               slot->modifiers.load(std::memory_order_relaxed) != 0) {
        OH_LOG_INFO(LOG_APP,
                    "modifiers heal slot=%{public}u: raw=0 tracked=0x%{public}x keycode=%{public}d, reset",
                    slotIdx, slot->modifiers.load(std::memory_order_relaxed), static_cast<int>(code));
        slot->modifiers.store(0, std::memory_order_relaxed);
        winc_ohos_modifiers_reset(slotIdx);
    }

    bool capsLock = false;
    OH_NativeXComponent_GetKeyEventCapsLockState(keyEvent, &capsLock);
    winc_ohos_key_event(slotIdx, static_cast<int32_t>(code), pressed ? 1 : 0, 0,
                        slot->modifiers.load(std::memory_order_relaxed), capsLock ? 1 : 0);
}

/*
 * 焦点/失焦复位（P2 终端批）：ArkUI 焦点切换（面板开关、Picker、系统组件抢焦）会
 * 吞掉修饰键抬起事件，自跟踪位永久卡住。失焦即复位；获焦同样复位（获焦前丢失的
 * 抬起无从分辨）。复位后立即通知应用侧（ModifiersChanged），不等下一个按键。
 */
void ResetStuckModifiers(InstanceSlot *slot, uint32_t slotIdx, const char *why)
{
    const uint32_t mods = slot->modifiers.load(std::memory_order_relaxed);
    if (mods != 0) {
        slot->modifiers.store(0, std::memory_order_relaxed);
        winc_ohos_modifiers_reset(slotIdx);
    }
    OH_LOG_INFO(LOG_APP, "xcomponent slot=%{public}u %{public}s focus event, mods 0x%{public}x -> 0",
                slotIdx, why, mods);
}

void OnFocusEventCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("focus");
        return;
    }
    ResetStuckModifiers(slot, slotIdx, "gain");
}

void OnBlurEventCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("blur");
        return;
    }
    ResetStuckModifiers(slot, slotIdx, "lose");
}

// ---------------------------------------------------------------------------
// 鼠标 / 滚轮 / 触摸
// ---------------------------------------------------------------------------

/*
 * 滚轮换算（P2 第三批缺陷修复）：OH_ArkUI_AxisEvent_GetVerticalAxisValue 对鼠标滚轮
 * 上报"单次滚动的角增量"（度，且已包含用户的滚动步长配置，见 SDK ui_input_event.h
 * GetVerticalAxisValue 注释），真机实测每物理格恒为 45°（2026-12-06 与 2026-12-10 两次
 * 实测一致，后者证据 docs/p2c_wheelglide_hilog.txt）。winc 侧把 LineDelta 的 1.0 当作
 * 一格（winc-app 的 wheel_step 每格 3 行，同 macOS），因此这里按固定 45°/格归一化。
 * 缺陷史：此前把 OH_ArkUI_AxisEvent_GetScrollStep（API 17，文档语义是"用户配置的滚动
 * 步长系数 scale factor"，2026-12-10 真机返回 3）误当作"每格角度"，45/3=15 被
 * AXIS_NOTCH_CLAMP 夹到 3，每物理格被放大 3 倍（编辑区 9 行/格、文件树 6.75 行/格），
 * 真机表现"文件树滚动太快"即此因；2026-12-06 该 API 曾返回 45（或 0 走回退），行为碰巧
 * 正确。GetScrollStep 语义为系数而非角度，一律不参与换算。
 * 单事件夹到 ±3 格，防止异常大值一次滚飞；亚格增量按小数下发，触控板仍平滑
 * （触控板 vertical 单位是 px，45px 视为一格，与 2026-12-06 已验证行为一致）。
 */
constexpr double AXIS_DEGREES_PER_NOTCH = 45.0;
constexpr double AXIS_NOTCH_CLAMP = 3.0;

void DispatchMouseEventCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("mouse");
        return;
    }
    OH_NativeXComponent_MouseEvent event;
    if (OH_NativeXComponent_GetMouseEvent(component, window, &event) != 0) {
        return;
    }
    /*
     * 坐标单位（P1.1 修复）：OH_NativeXComponent 的鼠标事件 x/y 在 PC 2in1 上是
     * “组件相对物理像素”，与触摸事件同一坐标系（真机实测：屏幕点 X 对应
     * event.x = X - XComponent 左缘）。winc 侧统一按 renderer.scale()
     * （= display.densityPixels = 1.9）把物理像素换算成逻辑像素，因此这里
     * 必须与触摸路径一样原样下发，不能再乘 scale——此前多乘了一次 1.9，导致
     * 悬停命中比指针低约 6~7 行（点击走触摸路径未受影响，这是“点击准、悬停偏”
     * 的根因）。
     */
    const double x = static_cast<double>(event.x);
    const double y = static_cast<double>(event.y);
    const uint32_t mods = slot->modifiers.load(std::memory_order_relaxed);

    switch (event.action) {
        case OH_NATIVEXCOMPONENT_MOUSE_PRESS: {
            slot->mouseButtons.fetch_or(event.button, std::memory_order_relaxed);
            winc_ohos_mouse_input(slotIdx, static_cast<uint32_t>(event.button), 1, mods);
            winc_ohos_cursor_moved(slotIdx, x, y, mods); // 点击时同步指针位置
            OH_LOG_INFO(LOG_APP, "mouse press slot=%{public}u button=0x%{public}x (%{public}.1f,%{public}.1f)",
                        slotIdx, static_cast<int>(event.button), x, y);
            break;
        }
        case OH_NATIVEXCOMPONENT_MOUSE_RELEASE: {
            slot->mouseButtons.fetch_and(~static_cast<uint32_t>(event.button), std::memory_order_relaxed);
            winc_ohos_mouse_input(slotIdx, static_cast<uint32_t>(event.button), 0, mods);
            winc_ohos_cursor_moved(slotIdx, x, y, mods); // 点击时同步指针位置
            OH_LOG_INFO(LOG_APP, "mouse release slot=%{public}u button=0x%{public}x (%{public}.1f,%{public}.1f)",
                        slotIdx, static_cast<int>(event.button), x, y);
            break;
        }
        case OH_NATIVEXCOMPONENT_MOUSE_CANCEL: {
            // 焦点丢失/事件流被系统回收（API 18）：清掉全部按键位，防止卡住"按住中"
            slot->mouseButtons.store(0, std::memory_order_relaxed);
            break;
        }
        case OH_NATIVEXCOMPONENT_MOUSE_MOVE: {
            // 限流日志：确认悬停移动持续送达且坐标与点击一致（前 10 条 + 之后每 60 条）
            const uint64_t n = slot->moveCount.fetch_add(1, std::memory_order_relaxed) + 1;
            if (n <= 10 || n % 60 == 0) {
                OH_LOG_INFO(LOG_APP, "mouse move slot=%{public}u #%{public}llu (%{public}.1f,%{public}.1f)",
                            slotIdx, static_cast<unsigned long long>(n), x, y);
            }
            winc_ohos_cursor_moved(slotIdx, x, y, mods);
            break;
        }
        default:
            break;
    }
}

void DispatchHoverEventCB(OH_NativeXComponent *component, bool isHover)
{
    // 悬停进出：不需要向 winc 报告（winc 无 hover 概念，P1 用 pointer 移动即可）
}

/* 滚轮：API 12 UIInputEvent 轴事件回调（MouseEvent 无滚轮字段） */
void OnAxisEventCB(OH_NativeXComponent *component, ArkUI_UIInputEvent *event, ArkUI_UIInputEvent_Type type)
{
    if (type != ARKUI_UIINPUTEVENT_TYPE_AXIS || event == nullptr) {
        OH_LOG_INFO(LOG_APP, "axis cb: skip type=%{public}d null=%{public}d",
                    static_cast<int>(type), event == nullptr ? 1 : 0);
        return;
    }
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("axis");
        return;
    }
    const double vertical = OH_ArkUI_AxisEvent_GetVerticalAxisValue(event);
    if (vertical == 0.0) {
        return; // 横向滚轮 P1 不消费
    }
    /*
     * 方向（P2 第三批缺陷修复）：winit-ohos 的 inject_mouse_wheel 约定"正数 = 向上滚"
     * （视图朝文档顶部移动，桌面经典约定：向后滚 = 看下方内容）。ArkUI 轴值的正负与该约定
     * 相反（SDK 文档：鼠标滚轮"positive for backward scrolling"，向后滚为正；真机实测
     * 2026-12-10 用户确认方向反了），因此取反。触摸板两指滚动（px 值）走同一回调，一并
     * 取反后与系统自然滚动方向一致（手指上移 = 内容上移 = 看下方内容）。
     */
    // 按固定的每格 45° 归一化；vertical 已含用户步长配置，GetScrollStep 是系数不参与换算
    double notches = -vertical / AXIS_DEGREES_PER_NOTCH;
    if (notches > AXIS_NOTCH_CLAMP) {
        notches = AXIS_NOTCH_CLAMP;
    } else if (notches < -AXIS_NOTCH_CLAMP) {
        notches = -AXIS_NOTCH_CLAMP;
    }
    OH_LOG_INFO(LOG_APP, "axis cb slot=%{public}u: vertical=%{public}f notches=%{public}f", slotIdx,
                vertical, notches);
    if (notches != 0.0) {
        winc_ohos_mouse_wheel(slotIdx, notches, slot->modifiers.load(std::memory_order_relaxed));
    }
}

void DispatchTouchEventCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        LogOrphanCallback("touch");
        return;
    }
    OH_NativeXComponent_TouchEvent event;
    if (OH_NativeXComponent_GetTouchEvent(component, window, &event) != 0) {
        return;
    }
    /*
     * 鼠标合成触摸过滤（P2 鼠标拖选修复，2026-12-11）：ArkUI 把鼠标按压/拖动合成
     * 触摸流发给触摸回调。winc 的触摸手势机把越界（SLOP=8px）的单指移动转成滚动，
     * 且 touch_blocks_mouse 用活跃触摸点拦截鼠标事件——真机上按住左键拖选表现为
     * 内容滚动而非选中文字（编辑器/终端同病）。真实鼠标事件（press/move/release，
     * P1.1 已校准坐标）走 DispatchMouseEventCB 且完整送达，因此这里把合成触摸
     * 整流丢弃，让鼠标事件接管选择。
     * 双重判定：① 事件来源为鼠标（GetTouchEventSourceType，API 12）；
     * ② 鼠标键正被按住（兜底：来源查询失败/未标鼠标时仍拦下绝大多数合成事件，
     * 代价是"按住鼠标同时手指触屏"这一罕见组合被丢——可接受）。
     * 必须连同合成的 DOWN 一起丢：winc 的长按菜单由 since+500ms 定时器驱动，
     * 悬挂的触摸起点会在 500ms 后弹菜单。
     */
    const bool mouseHeld = slot->mouseButtons.load(std::memory_order_relaxed) != 0;
    OH_NativeXComponent_EventSourceType sourceType = OH_NATIVEXCOMPONENT_SOURCE_TYPE_UNKNOWN;
    const int32_t sourceRet =
        OH_NativeXComponent_GetTouchEventSourceType(component, event.id, &sourceType);
    const bool fromMouse = sourceRet == 0 && sourceType == OH_NATIVEXCOMPONENT_SOURCE_TYPE_MOUSE;
    if (fromMouse || mouseHeld) {
        const uint64_t n = slot->droppedTouch.fetch_add(1, std::memory_order_relaxed) + 1;
        if (n <= 10 || n % 120 == 0) {
            OH_LOG_INFO(LOG_APP,
                        "drop mouse-synth touch slot=%{public}u #%{public}llu type=%{public}d"
                        " src=%{public}d ret=%{public}d held=%{public}d",
                        slotIdx, static_cast<unsigned long long>(n), static_cast<int>(event.type),
                        static_cast<int>(sourceType), static_cast<int>(sourceRet), mouseHeld ? 1 : 0);
        }
        return;
    }
    // SDK 触摸枚举（DOWN=0/UP=1/MOVE=2/CANCEL=3）→ 胶水相位（0=Started/1=Moved/2=Ended/3=Cancelled）
    uint32_t phase = 0xff;
    switch (event.type) {
        case OH_NATIVEXCOMPONENT_DOWN:
            phase = 0;
            break;
        case OH_NATIVEXCOMPONENT_MOVE:
            phase = 1;
            break;
        case OH_NATIVEXCOMPONENT_UP:
            phase = 2;
            break;
        case OH_NATIVEXCOMPONENT_CANCEL:
            phase = 3;
            break;
        default:
            return;
    }
    winc_ohos_touch(slotIdx, phase, static_cast<double>(event.x), static_cast<double>(event.y),
                    static_cast<uint64_t>(static_cast<uint32_t>(event.id)), event.force);
}

// ---------------------------------------------------------------------------
// 前后台（surface show/hide，API 12）→ winit Focused
// ---------------------------------------------------------------------------

void OnSurfaceShowCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    if (SlotAt(slotIdx) == nullptr) {
        LogOrphanCallback("surface-show");
        return;
    }
    winc_ohos_focused(slotIdx, 1);
    OH_LOG_INFO(LOG_APP, "app foreground slot=%{public}u -> focused", slotIdx);
}

void OnSurfaceHideCB(OH_NativeXComponent *component, void *window)
{
    const uint32_t slotIdx = SlotIndexOf(component);
    if (SlotAt(slotIdx) == nullptr) {
        LogOrphanCallback("surface-hide");
        return;
    }
    winc_ohos_focused(slotIdx, 0);
    OH_LOG_INFO(LOG_APP, "app background slot=%{public}u -> unfocused", slotIdx);
}

} // namespace

// ---------------------------------------------------------------------------
// 呈现回调（winc-app 线程调用，render_bridge.h v11 契约：slot 首参）
// ---------------------------------------------------------------------------

extern "C" int32_t WincPresentFrame(uint32_t slotIdx, const uint32_t *pixels, uint32_t width,
                                    uint32_t height)
{
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        return 1; // 越界槽位（不应发生）：按未画成帧返回
    }
    if (pixels == nullptr || width == 0 || height == 0) {
        return 1;
    }
    /*
     * 12-06 退出崩溃修复（docs/P2-进度.md Phase 4）：slot->mutex 覆盖整个呈现过程。
     * 旧实现锁内拷贝窗口指针、锁外调用 NDK，OnSurfaceDestroyedCB（退出/销毁路径）可
     * 在拷贝之后置空并释放 NativeWindow（XComponent 契约：回调返回后引用计数递减、
     * 归零即释放），渲染线程拿悬垂指针调 OH_NativeWindow_NativeWindowRequestBuffer →
     * SIGSEGV（faultlog cppcrash-...-20261206103709，崩溃线程 winc-app）。全程持锁后：
     * 销毁回调阻塞至 in-flight 帧完成才置空（回调期间窗口仍有效），其后 present 在
     * NULL 检查处提前返回；UnmapAllBuffers 与 FindOrMapBuffer 也因此互斥。
     * v11 起锁粒度从全局收窄到槽：多实例呈现互不阻塞，单实例语义不变。
     */
    std::lock_guard<std::mutex> lock(slot->mutex);
    OHNativeWindow *window = slot->window;
    if (window == nullptr) {
        slot->presentFail.fetch_add(1, std::memory_order_relaxed);
        return 1;
    }
    // surface 变化（全屏切换 → buffer 队列重建）后，统一失效映射缓存
    if (slot->surfaceDirty.exchange(false, std::memory_order_acq_rel)) {
        UnmapAllBuffers(slot);
    }

    OHNativeWindowBuffer *buffer = nullptr;
    int fenceFd = -1;
    int32_t ret = OH_NativeWindow_NativeWindowRequestBuffer(window, &buffer, &fenceFd);
    if (ret != 0 || buffer == nullptr) {
        slot->presentFail.fetch_add(1, std::memory_order_relaxed);
        return 1;
    }

    MappedBuffer *mapped = FindOrMapBuffer(slot, buffer);
    if (mapped == nullptr) {
        /*
         * 映射缓存满：窗口最小化/还原等操作会重建 buffer 队列（新 buffer 指针），
         * 旧缓存条目不被逐出（p2b 会话 11:02 "mapped cache full" 现场）。整体失效
         * 旧映射（持锁，无并发使用；条目另持 Reference，unmap 不影响在屏帧）后重试。
         */
        UnmapAllBuffers(slot);
        mapped = FindOrMapBuffer(slot, buffer);
    }
    if (mapped == nullptr || mapped->width <= 0 || mapped->height <= 0 || mapped->virAddr == nullptr) {
        slot->presentFail.fetch_add(1, std::memory_order_relaxed);
        /*
         * 12-10 冻屏根因修复：RequestBuffer 取出的 buffer 必须归还队列，否则每次
         * map 失败永久占用一块队列 buffer；队列耗尽后 RequestBuffer 每次 IPC 阻塞
         * 3s 超时返回 40601000，渲染永久冻屏（hilog 特征：DFX_BlockMonitor cost
         * 3000 ms + RequestBuffer ret:40601000 循环）。AbortBuffer 归还；fenceFd
         * 由本端关闭（FlushBuffer 才由系统关闭）。
         */
        if (fenceFd >= 0) {
            close(fenceFd);
        }
        OH_NativeWindow_NativeWindowAbortBuffer(window, buffer);
        return 1;
    }

    // 快照（u32 位序 A<<24|R<<16|G<<8|B，紧凑行距）→ RGBX_8888（u32 位序 X<<24|B<<16|G<<8|R）：
    // R/B 字节位互换并丢弃 alpha，按 RequestBuffer stride 逐行写。P0 M6 真机验证过的转换式。
    const uint32_t rows = height < static_cast<uint32_t>(mapped->height)
                              ? height : static_cast<uint32_t>(mapped->height);
    const uint32_t cols = width < static_cast<uint32_t>(mapped->width)
                              ? width : static_cast<uint32_t>(mapped->width);
    const uint32_t dstPitch = (mapped->strideBytes >= static_cast<int32_t>(cols * 4))
                                  ? static_cast<uint32_t>(mapped->strideBytes) / 4 : cols;
    uint32_t *dstBase = static_cast<uint32_t *>(mapped->virAddr);
    for (uint32_t y = 0; y < rows; y++) {
        const uint32_t *src = pixels + y * width;
        uint32_t *dst = dstBase + y * dstPitch;
        for (uint32_t x = 0; x < cols; x++) {
            const uint32_t s = src[x];
            dst[x] = ((s & 0x00ff0000) >> 16) | (s & 0x0000ff00) | ((s & 0x000000ff) << 16);
        }
    }

    // 全幅脏区提交；fenceFd 由系统关闭
    Region region{nullptr, 0};
    OH_NativeWindow_NativeWindowFlushBuffer(window, buffer, fenceFd, region);

    const uint64_t n = slot->presentCount.fetch_add(1, std::memory_order_relaxed) + 1;
    if (n % 240 == 0) {
        OH_LOG_INFO(LOG_APP, "presented slot=%{public}u %{public}llu frames (fail=%{public}llu)", slotIdx,
                    static_cast<unsigned long long>(n),
                    static_cast<unsigned long long>(slot->presentFail.load()));
    }
    return 0;
}

void WincSetScale(uint32_t slotIdx, double scale)
{
    InstanceSlot *slot = SlotAt(slotIdx);
    if (slot == nullptr) {
        return;
    }
    if (scale > 0.0) {
        slot->scale.store(scale, std::memory_order_relaxed);
    }
}

/*
 * 解析 XComponent id 携带的槽号（`winc_surface_<N>`，N 为 0..WINC_MAX_SLOTS-1
 * 十进制）。可解析且合法返回槽号；其余（前缀不符/数字越界/尾随杂字符）返回 -1。
 */
int32_t ParseSurfaceIdSlot(const char *id)
{
    const size_t prefixLen = strlen(WINC_SURFACE_ID_PREFIX);
    if (id == nullptr || strncmp(id, WINC_SURFACE_ID_PREFIX, prefixLen) != 0) {
        return -1;
    }
    char *end = nullptr;
    const unsigned long parsed = strtoul(id + prefixLen, &end, 10);
    if (end == id + prefixLen || *end != '\0' || parsed >= WINC_MAX_SLOTS) {
        return -1;
    }
    return static_cast<int32_t>(parsed);
}

/*
 * 预占一个实例槽（P4-A Step 3：EntryAbility onCreate 调用，napi claimSlot）。
 * 页面加载前锁定槽号（LocalStorage 传给页面），防两个 UIAbility 并发抢同号；
 * 只置 claimed 标记，真正绑定路由键在 WincRegisterXComponent（页面 XComponent
 * id 携带同槽号）。claimed 未绑定的槽对本函数不可见。
 * 返回预占的槽位号；表满返回 WINC_MAX_SLOTS。
 */
uint32_t WincClaimSlot(void)
{
    std::lock_guard<std::mutex> lock(g_slotMutex);
    for (uint32_t i = 0; i < WINC_MAX_SLOTS; i++) {
        if (g_slots[i].component == nullptr && !g_slots[i].claimed) {
            g_slots[i].claimed = true;
            OH_LOG_INFO(LOG_APP, "claimSlot slot=%{public}u", i);
            return i;
        }
    }
    OH_LOG_ERROR(LOG_APP, "claimSlot: slot table full (%{public}d instances)", WINC_MAX_SLOTS);
    return WINC_MAX_SLOTS;
}

/*
 * 注册回调并绑定实例槽（multiton：每 OH_NativeXComponent 一次）。
 * XComponent id 可解析出槽号（`winc_surface_<N>`）时绑定该槽（claim 预占过的
 * 号在这里落到路由键——claimed 与否都绑，id 是页面侧槽位契约的权威表达）。
 * id 指定槽已被其它组件占用 = 槽位契约破坏：拒绝注册（返回 WINC_MAX_SLOTS，
 * 不抢占既有路由，日志留证）。id 不可解析（旧契约/异常 id）回退首个空闲
 * 未预占槽。全表占满拒绝注册：该实例无输入/呈现（仅日志，不崩溃）。
 */
uint32_t WincRegisterXComponent(OH_NativeXComponent *nativeXComponent)
{
    if (nativeXComponent == nullptr) {
        return WINC_MAX_SLOTS;
    }

    /* idSize 为容量语义（探针批实证：传 sizeof 才能取回 id；传 0 恒空串） */
    char id[OH_XCOMPONENT_ID_LEN_MAX + 1] = {0};
    uint64_t idSize = sizeof(id);
    OH_NativeXComponent_GetXComponentId(nativeXComponent, id, &idSize);
    const int32_t idSlot = ParseSurfaceIdSlot(id);

    uint32_t slotIdx = WINC_MAX_SLOTS;
    bool contractViolation = false;
    {
        std::lock_guard<std::mutex> lock(g_slotMutex);
        if (idSlot >= 0) {
            if (g_slots[idSlot].component == nullptr) {
                g_slots[idSlot].component = nativeXComponent;
                g_slots[idSlot].claimed = true;
                slotIdx = static_cast<uint32_t>(idSlot);
            } else {
                /* id 指定槽已绑其它组件：不抢占（跨实例路由错乱比无路由更糟） */
                contractViolation = true;
            }
        }
        if (slotIdx == WINC_MAX_SLOTS && !contractViolation) {
            /* 回退：首个空闲未预占槽（旧 id 契约/未 claim 的非常规入口） */
            for (uint32_t i = 0; i < WINC_MAX_SLOTS; i++) {
                if (g_slots[i].component == nullptr && !g_slots[i].claimed) {
                    g_slots[i].component = nativeXComponent;
                    g_slots[i].claimed = true;
                    slotIdx = i;
                    break;
                }
            }
        }
    }
    if (contractViolation) {
        OH_LOG_ERROR(LOG_APP, "register rejected: id slot=%{public}d already bound (id=%{public}s)",
                     idSlot, id);
        return WINC_MAX_SLOTS;
    }
    if (slotIdx == WINC_MAX_SLOTS) {
        OH_LOG_ERROR(LOG_APP, "slot table full (%{public}d instances), reject register id=%{public}s",
                     WINC_MAX_SLOTS, id);
        return WINC_MAX_SLOTS;
    }
    OH_LOG_INFO(LOG_APP, "register slot=%{public}u id=%{public}s (id-parsed=%{public}d)", slotIdx, id,
                idSlot);

    static OH_NativeXComponent_Callback surfaceCallback;
    surfaceCallback.OnSurfaceCreated = OnSurfaceCreatedCB;
    surfaceCallback.OnSurfaceChanged = OnSurfaceChangedCB;
    surfaceCallback.OnSurfaceDestroyed = OnSurfaceDestroyedCB;
    surfaceCallback.DispatchTouchEvent = DispatchTouchEventCB;
    int32_t ret = OH_NativeXComponent_RegisterCallback(nativeXComponent, &surfaceCallback);
    OH_LOG_INFO(LOG_APP, "register surface/touch callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    static OH_NativeXComponent_MouseEvent_Callback mouseCallback;
    mouseCallback.DispatchMouseEvent = DispatchMouseEventCB;
    mouseCallback.DispatchHoverEvent = DispatchHoverEventCB;
    ret = OH_NativeXComponent_RegisterMouseEventCallback(nativeXComponent, &mouseCallback);
    OH_LOG_INFO(LOG_APP, "register mouse callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    ret = OH_NativeXComponent_RegisterKeyEventCallback(nativeXComponent, OnKeyEventCB);
    OH_LOG_INFO(LOG_APP, "register key callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    // 焦点/失焦回调（P2 终端批）：复位被焦点切换卡住的修饰键位
    ret = OH_NativeXComponent_RegisterFocusEventCallback(nativeXComponent, OnFocusEventCB);
    OH_LOG_INFO(LOG_APP, "register focus callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    ret = OH_NativeXComponent_RegisterBlurEventCallback(nativeXComponent, OnBlurEventCB);
    OH_LOG_INFO(LOG_APP, "register blur callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    ret = OH_NativeXComponent_RegisterUIInputEventCallback(nativeXComponent, OnAxisEventCB,
                                                           ARKUI_UIINPUTEVENT_TYPE_AXIS);
    OH_LOG_INFO(LOG_APP, "register axis(wheel) callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    ret = OH_NativeXComponent_RegisterSurfaceShowCallback(nativeXComponent, OnSurfaceShowCB);
    OH_LOG_INFO(LOG_APP, "register surface show callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    ret = OH_NativeXComponent_RegisterSurfaceHideCallback(nativeXComponent, OnSurfaceHideCB);
    OH_LOG_INFO(LOG_APP, "register surface hide callback slot=%{public}u ret=%{public}d", slotIdx, ret);

    return slotIdx;
}

/*
 * 显式释放实例槽（ArkTS onDestroy → napi releaseSlot）。
 * 先清路由键与 claimed 预占标记（之后的迟发回调在 SlotIndexOf 落空，安全
 * 丢弃；槽位重新对 claimSlot/注册回退可见），再在槽锁内清 surface/映射缓存。
 * 槽结构本身是静态数组元素，迟发的 WincPresentFrame(slot) 拿到已清空槽只是
 * window==nullptr 早退（内存安全）。重复释放静默成功（component 空且未预占
 * 即视为本就空闲）。
 */
uint32_t WincReleaseSlot(uint32_t slotIdx)
{
    if (slotIdx >= WINC_MAX_SLOTS) {
        OH_LOG_WARN(LOG_APP, "releaseSlot invalid slot=%{public}u", slotIdx);
        return 1;
    }
    InstanceSlot *slot = &g_slots[slotIdx];
    {
        std::lock_guard<std::mutex> lock(g_slotMutex);
        if (slot->component == nullptr && !slot->claimed) {
            return 0; // 本就空闲：幂等
        }
        slot->component = nullptr;
        slot->claimed = false;
    }
    {
        std::lock_guard<std::mutex> lock(slot->mutex);
        slot->window = nullptr;
        UnmapAllBuffers(slot);
    }
    slot->surfaceDirty.store(false, std::memory_order_relaxed);
    slot->scale.store(1.0, std::memory_order_relaxed);
    slot->modifiers.store(0, std::memory_order_relaxed);
    slot->modifierRawLive.store(false, std::memory_order_relaxed);
    slot->mouseButtons.store(0, std::memory_order_relaxed);
    OH_LOG_INFO(LOG_APP, "releaseSlot slot=%{public}u ok (presents=%{public}llu fail=%{public}llu)",
                slotIdx, static_cast<unsigned long long>(slot->presentCount.load()),
                static_cast<unsigned long long>(slot->presentFail.load()));
    return 0;
}
