/*
 * napi_init.cpp — ArkTS ↔ native 桥（libentry.so 注册模块）。
 *
 * ABI v11（P4-A multiton）：实例级导出全部带 `slot` 首参（number，0..7）。
 * 槽位契约（Step 3 起）：EntryAbility onCreate claimSlot() 预占槽号（无 slot
 * 参，返回 0..7 / -1 表满）→ LocalStorage 传给页面 → XComponent id
 * `winc_surface_<N>` 注册绑定 → onDestroy releaseSlot(slot) 归还。
 * fsProbe/activateUri 为进程级诊断，不带 slot。
 */
#include "napi/native_api.h"

#include "render_bridge.h"
#include "xcomp.h"

#include <ace/xcomponent/native_interface_xcomponent.h>
#include <filemanagement/fileshare/oh_file_share.h>
#include <hilog/log.h>

#include <dirent.h>
#include <errno.h>
#include <string.h>
#include <sys/stat.h>

#include <string>
#include <vector>

#undef LOG_DOMAIN
#undef LOG_TAG
#define LOG_DOMAIN 0x0057
#define LOG_TAG "winc.p1"

/*
 * 启动真实 winc-app（P4-A v11：slot 首参）。
 * 返回 0 = 已启动/运行中；1 = winc-app 线程已结束；2 = 派生失败；
 * 3 = 槽位暂不支持（Step 1 仅 slot 0）；100+ = 参数错误
 */
static napi_value StartApp(napi_env env, napi_callback_info info)
{
    size_t argc = 3;
    napi_value args[3] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 3) {
        napi_throw_error(env, nullptr, "startApp requires 3 arguments (slot, density, filesDir)");
        return nullptr;
    }

    uint32_t slot = 0;
    if (napi_get_value_uint32(env, args[0], &slot) != napi_ok) {
        napi_throw_error(env, nullptr, "startApp: slot must be a number (0..7)");
        return nullptr;
    }

    double density = 1.0;
    if (napi_get_value_double(env, args[1], &density) != napi_ok || density <= 0.0) {
        napi_throw_error(env, nullptr, "startApp: density must be a positive number");
        return nullptr;
    }

    char filesDir[4096] = {0};
    size_t len = 0;
    if (napi_get_value_string_utf8(env, args[2], filesDir, sizeof(filesDir), &len) != napi_ok ||
        len == 0) {
        napi_throw_error(env, nullptr, "startApp: filesDir must be a non-empty string");
        return nullptr;
    }

    WincSetScale(slot, density);
    // HOME 落应用沙箱 filesDir：winc-config 的配置/状态/备份都在其下
    winc_ohos_set_env("HOME", filesDir);
    // 整帧呈现回调（xcomp.cpp）：draw() 快照 → OHNativeWindow（v11：slot 首参）
    winc_ohos_set_present_fn(WincPresentFrame);
    const int32_t status = winc_ohos_start_app(slot);
    OH_LOG_INFO(LOG_APP,
                "startApp slot=%{public}u density=%{public}.2f filesDir=%{public}s status=%{public}d",
                slot, density, filesDir, status);

    napi_value result = nullptr;
    napi_create_int32(env, status, &result);
    return result;
}

/*
 * slot 首参解析（v11 实例级导出通用）：非法（非 number）抛错返回 false。
 */
static bool ParseSlot(napi_env env, napi_value value, uint32_t *slot)
{
    if (napi_get_value_uint32(env, value, slot) != napi_ok) {
        napi_throw_error(env, nullptr, "slot must be a number (0..7)");
        return false;
    }
    return true;
}

/* stopApp(slot) -> number：请求关闭（注入 CloseRequested，winc-app 关闭全部窗口后
 * 事件循环自然退出）；返回当前是否仍在运行 */
static napi_value StopApp(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    winc_ohos_close_requested(slot);
    napi_value result = nullptr;
    napi_create_uint32(env, winc_ohos_app_running(slot), &result);
    return result;
}

/* appRunning(slot) -> boolean：winc-app 线程判活（诊断/看门） */
static napi_value AppRunning(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    napi_value result = nullptr;
    napi_get_boolean(env, winc_ohos_app_running(slot) != 0, &result);
    return result;
}

/* getVersion() -> WincStatusInfo：诊断聚合（v11 版本号；running/imeAllowed
 * 按 slot 0 查询——Step 1 单实例，Step 3 起由实例各自的轮询导出承载） */
static napi_value GetVersion(napi_env env, napi_callback_info info)
{
    napi_value result = nullptr;
    napi_create_object(env, &result);

    napi_value version = nullptr;
    napi_create_uint32(env, winc_ohos_version(), &version);
    napi_set_named_property(env, result, "version", version);

    napi_value running = nullptr;
    napi_get_boolean(env, winc_ohos_app_running(0) != 0, &running);
    napi_set_named_property(env, result, "running", running);

    napi_value imeAllowed = nullptr;
    napi_get_boolean(env, winc_ohos_ime_allowed(0) != 0, &imeAllowed);
    napi_set_named_property(env, result, "imeAllowed", imeAllowed);

    return result;
}

/* fsProbe(path: string) -> number：诊断（T017 空树排查）——stat + read_dir 该路径。
 * 返回：目录条目数（不含 . / ..）；stat 失败 -1；opendir 失败 -2；细节走 hilog。 */
static napi_value FsProbe(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    char path[4096] = {0};
    size_t len = 0;
    if (argc != 1 || napi_get_value_string_utf8(env, args[0], path, sizeof(path), &len) != napi_ok ||
        len == 0) {
        napi_throw_error(env, nullptr, "fsProbe requires 1 non-empty string argument");
        return nullptr;
    }

    struct stat st;
    if (stat(path, &st) != 0) {
        OH_LOG_INFO(LOG_APP, "fsProbe stat FAILED path=%{public}s errno=%{public}d", path, errno);
        napi_value result = nullptr;
        napi_create_int32(env, -1, &result);
        return result;
    }
    OH_LOG_INFO(LOG_APP, "fsProbe stat ok path=%{public}s isDir=%{public}d size=%{public}ld mode=%{public}o",
                path, S_ISDIR(st.st_mode) ? 1 : 0, static_cast<long>(st.st_size), st.st_mode & 0777);

    DIR *dir = opendir(path);
    if (dir == nullptr) {
        OH_LOG_INFO(LOG_APP, "fsProbe opendir FAILED path=%{public}s errno=%{public}d", path, errno);
        napi_value result = nullptr;
        napi_create_int32(env, -2, &result);
        return result;
    }
    int32_t count = 0;
    struct dirent *entry = nullptr;
    while ((entry = readdir(dir)) != nullptr) {
        if (strcmp(entry->d_name, ".") == 0 || strcmp(entry->d_name, "..") == 0) {
            continue;
        }
        if (count < 20) {
            OH_LOG_INFO(LOG_APP, "fsProbe entry[%{public}d]=%{public}s type=%{public}d", count, entry->d_name,
                        entry->d_type);
        }
        count++;
    }
    closedir(dir);
    OH_LOG_INFO(LOG_APP, "fsProbe readdir done path=%{public}s count=%{public}d", path, count);
    napi_value result = nullptr;
    napi_create_int32(env, count, &result);
    return result;
}

/*
 * activateUri(uri: string) -> number（T016/T017）：激活已持久化授权的 URI（同步，native
 * OH_FileShare_ActivatePermission）。鸿蒙 PC 上持久化授权只入库不生效——新进程里
 * stat 可过、readdir/opendir 报 EPERM（hmmac 策略未激活），必须在启动恢复现场前激活。
 * 返回 0 = 激活成功；其余为 FileShare 错误码（含未持久化 13900042 等）。
 */
static napi_value ActivateUri(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    char uri[4096] = {0};
    size_t len = 0;
    if (argc != 1 || napi_get_value_string_utf8(env, args[0], uri, sizeof(uri), &len) != napi_ok ||
        len == 0) {
        napi_throw_error(env, nullptr, "activateUri requires 1 non-empty string argument");
        return nullptr;
    }

    FileShare_PolicyInfo policy = {uri, static_cast<unsigned int>(len),
                                   FileShare_OperationMode::READ_MODE |
                                       FileShare_OperationMode::WRITE_MODE};
    FileShare_PolicyErrorResult *result = nullptr;
    unsigned int resultNum = 0;
    auto ret = OH_FileShare_ActivatePermission(&policy, 1, &result, &resultNum);
    if (ret != ERR_OK) {
        for (unsigned int i = 0; i < resultNum; i++) {
            OH_LOG_INFO(LOG_APP, "activateUri FAILED uri=%{public}s code=%{public}u reason=%{public}s",
                        uri, result[i].code, result[i].message);
        }
    } else {
        OH_LOG_INFO(LOG_APP, "activateUri ok uri=%{public}s", uri);
    }
    OH_FileShare_ReleasePolicyErrorResult(result, resultNum);

    napi_value napiRet = nullptr;
    napi_create_uint32(env, ret, &napiRet);
    return napiRet;
}

/*
 * ===================== 文件面板通道（US2/T015） =====================
 */

static napi_value Int32Value(napi_env env, int32_t value)
{
    napi_value result = nullptr;
    napi_create_int32(env, value, &result);
    return result;
}

/* setStartupFolder(slot, path: string) -> number：最近授权工作区（T016，须在
 * startApp 之前调用） */
static napi_value SetStartupFolder(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 2 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    char path[4096] = {0};
    size_t len = 0;
    if (napi_get_value_string_utf8(env, args[1], path, sizeof(path), &len) != napi_ok) {
        napi_throw_error(env, nullptr, "setStartupFolder: path must be a string");
        return nullptr;
    }
    const int32_t status = winc_ohos_set_startup_folder(slot, len > 0 ? path : nullptr);
    OH_LOG_INFO(LOG_APP, "setStartupFolder slot=%{public}u path=%{public}s status=%{public}d", slot, path,
                status);
    return Int32Value(env, status);
}

/*
 * takePickRequest(slot) -> WincPickRequest | null
 * - panel: 0=选文件 1=选目录 2=保存；name: 保存面板的建议文件名
 * - null = 无待处理请求（ArkTS 定时轮询，~300ms）
 */
static napi_value TakePickRequest(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    uint32_t panel = 0;
    char name[4096] = {0};
    if (winc_ohos_take_pick_request(slot, &panel, name, sizeof(name)) == 0) {
        napi_value result = nullptr;
        napi_get_null(env, &result);
        return result;
    }
    napi_value result = nullptr;
    napi_create_object(env, &result);
    napi_value panelValue = nullptr;
    napi_create_uint32(env, panel, &panelValue);
    napi_set_named_property(env, result, "panel", panelValue);
    napi_value nameValue = nullptr;
    napi_create_string_utf8(env, name, NAPI_AUTO_LENGTH, &nameValue);
    napi_set_named_property(env, result, "name", nameValue);
    return result;
}

/*
 * pickResult(slot, path: string | null) -> number：回投选择结果。
 * - path = fileUri.FileUri(uri).path 转出的真实路径；null/空串 = 用户取消
 */
static napi_value PickResult(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 2 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }

    napi_valuetype type = napi_undefined;
    const bool hasPath = napi_typeof(env, args[1], &type) == napi_ok && type == napi_string;
    if (!hasPath) {
        // 有参数但不是 string/null/undefined：参数错误（null/undefined 走取消）
        if (type != napi_null && type != napi_undefined) {
            napi_throw_error(env, nullptr, "pickResult: path must be a string or null");
            return nullptr;
        }
    }
    if (!hasPath) {
        winc_ohos_pick_result(slot, nullptr);
        return Int32Value(env, 0);
    }
    char path[4096] = {0};
    if (napi_get_value_string_utf8(env, args[1], path, sizeof(path), nullptr) != napi_ok) {
        // 读不出字符串按取消处理，保证回投必达（请求不能悬空）
        winc_ohos_pick_result(slot, nullptr);
        return Int32Value(env, 0);
    }
    OH_LOG_INFO(LOG_APP, "pickResult slot=%{public}u path=%{public}s", slot, path);
    winc_ohos_pick_result(slot, path);
    return Int32Value(env, 0);
}

/* pickFailed(slot, message: string) -> number：回投失败与原因（Picker 异常/降级路径） */
static napi_value PickFailed(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 2 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }

    char message[4096] = {0};
    napi_valuetype type = napi_undefined;
    if (napi_typeof(env, args[1], &type) != napi_ok || type != napi_string) {
        napi_throw_error(env, nullptr, "pickFailed: message must be a string");
        return nullptr;
    }
    napi_get_value_string_utf8(env, args[1], message, sizeof(message), nullptr);
    OH_LOG_INFO(LOG_APP, "pickFailed slot=%{public}u message=%{public}s", slot, message);
    winc_ohos_pick_failed(slot, message);
    return Int32Value(env, 0);
}

/*
 * ===================== 系统打开桥（P3 系统集成批） =====================
 */

/*
 * takeOpenRequest(slot) -> WincOpenRequest | null
 * - kind: 0=链接（openLink/默认应用） 1=文件（viewData 默认应用） 2=定位（文件管理器）
 * - target: URL 或本地路径（定位时为原文件路径，父目录由 ArkTS 推导）
 * - null = 无待处理请求（ArkTS 定时轮询，~300ms；一次一条，取出即消费）
 */
static napi_value TakeOpenRequest(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    uint32_t kind = 0;
    char target[4096] = {0};
    if (winc_ohos_take_open_request(slot, &kind, target, sizeof(target)) == 0) {
        napi_value result = nullptr;
        napi_get_null(env, &result);
        return result;
    }
    OH_LOG_INFO(LOG_APP, "takeOpenRequest slot=%{public}u kind=%{public}u target=%{public}s", slot, kind,
                target);
    napi_value result = nullptr;
    napi_create_object(env, &result);
    napi_value kindValue = nullptr;
    napi_create_uint32(env, kind, &kindValue);
    napi_set_named_property(env, result, "kind", kindValue);
    napi_value targetValue = nullptr;
    napi_create_string_utf8(env, target, NAPI_AUTO_LENGTH, &targetValue);
    napi_set_named_property(env, result, "target", targetValue);
    return result;
}

/* ===================== IME 桥（US5，T024） ===================== */

/* imeAllowed(slot) -> boolean：winc-app 当前是否允许 IME 输入（takes_text 门控）。
 * ArkTS ~250ms 轮询：true 且未挂载 → attach；false 且已挂载 → detach。 */
static napi_value ImeAllowed(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    napi_value result = nullptr;
    napi_get_boolean(env, winc_ohos_ime_allowed(slot) != 0, &result);
    return result;
}

/*
 * takeImeCursorArea(slot) -> [x, y, w, h] | null：一次性取走 winc-app 经
 * Window::set_ime_cursor_area 上报的光标区（窗口相对物理像素）；
 * null = 自上次消费后无新上报（winc 侧按区域变化去重）。
 * ArkTS 叠加窗口偏移（windowProperties.rect）换算 CursorInfo
 * （屏幕绝对物理像素）后 updateCursor 锚定候选窗。
 */
static napi_value TakeImeCursorArea(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    double area[4] = {0.0, 0.0, 0.0, 0.0};
    if (winc_ohos_take_ime_cursor_area(slot, area) == 0) {
        napi_value result = nullptr;
        napi_get_null(env, &result);
        return result;
    }
    napi_value result = nullptr;
    napi_create_array_with_length(env, 4, &result);
    for (uint32_t i = 0; i < 4; i++) {
        napi_value element = nullptr;
        napi_create_double(env, area[i], &element);
        napi_set_element(env, result, i, element);
    }
    return result;
}

/*
 * imeCommit(slot, text: string) -> number：框架通道 on('insertText') 提交文本 →
 * Ime::Commit 喂 winc-app 既有插入路径。返回 1 = 已注入。
 */
static napi_value ImeCommit(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 2 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    char text[4096] = {0};
    size_t len = 0;
    if (napi_get_value_string_utf8(env, args[1], text, sizeof(text), &len) != napi_ok) {
        napi_throw_error(env, nullptr, "imeCommit requires 1 string argument");
        return nullptr;
    }
    OH_LOG_INFO(LOG_APP, "imeCommit slot=%{public}u text=[%{public}s] len=%{public}zu", slot, text, len);
    napi_value result = nullptr;
    napi_create_uint32(env, winc_ohos_ime_commit(slot, text), &result);
    return result;
}

/*
 * imeDeleteLeft(slot, count: number) -> number：框架通道 on('deleteLeft') 退格 →
 * 合成 BACKSPACE 键对（每字符一对按下/抬起）走 winc-app 既有退格路径。
 */
static napi_value ImeDeleteLeft(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 2 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    int32_t count = 0;
    if (napi_get_value_int32(env, args[1], &count) != napi_ok || count <= 0) {
        napi_throw_error(env, nullptr, "imeDeleteLeft requires 1 positive number argument");
        return nullptr;
    }
    OH_LOG_INFO(LOG_APP, "imeDeleteLeft slot=%{public}u count=%{public}d", slot, count);
    winc_ohos_ime_delete_left(slot, static_cast<uint32_t>(count));
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * imeEnter(slot) -> number：框架通道 on('sendFunctionKey') 回车（T027）——框架在
 * 输入连接存活时吞掉硬件回车并以功能键回调转投；合成 ENTER（2054）键对走
 * winc-app 既有回车路径（palette 执行 / 搜索对话框运行 / 编辑器换行）。
 */
static napi_value ImeEnter(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    OH_LOG_INFO(LOG_APP, "imeEnter slot=%{public}u", slot);
    winc_ohos_ime_enter(slot);
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * ===================== 拖放桥（P4-B） =====================
 * 路线定案（真机实证）：NativeDrag C API 的 registerNodeEvent 对 ArkTS 声明的
 * XComponent 节点返回 106103（ARKTS_NODE_NOT_SUPPORTED——NODE_ON_DRAG_* 仅
 * native createNode 节点可注册），native 直连路线不可行。改走 ArkTS 通用拖放
 * 事件桥：Index.ets XComponent 挂 onDragEnter/Move/Leave/onDrop，ArkTS 侧解析
 * UDMF（unifiedDataChannel + fileUri.FileUri(uri).path），经下列导出转发进
 * Rust（winc_ohos_drag_*，ABI v11 带 slot）。坐标为物理像素窗口相对坐标
 * （ArkTS 侧 vp 已乘 density）。
 */

/*
 * dragHover(slot, x: number, y: number) -> number：拖入物经过窗口（onDragEnter/
 * onDragMove）转发。Rust 侧合成 CursorMoved（拖拽期间系统停发真实鼠标事件，
 * 持续刷新 winc-app pointer.mouse——ohos drop_point() 回退数据源）+
 * HoveredFile（开启 file_drop 的 60Hz 落点跟踪）。
 */
static napi_value DragHover(napi_env env, napi_callback_info info)
{
    size_t argc = 3;
    napi_value args[3] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 3 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    double x = 0.0;
    double y = 0.0;
    if (napi_get_value_double(env, args[1], &x) != napi_ok ||
        napi_get_value_double(env, args[2], &y) != napi_ok) {
        napi_throw_error(env, nullptr, "dragHover requires (slot, x: number, y: number)");
        return nullptr;
    }
    winc_ohos_drag_hover(slot, x, y);
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/* dragLeave(slot) -> number：拖入物离开窗口/拖拽取消（onDragLeave；接收方无
 * onDragEnd）→ HoveredFileCancelled，落点高亮消失。 */
static napi_value DragLeave(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    winc_ohos_drag_leave(slot);
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * dragDrop(slot, paths: string[], x: number, y: number) -> number：拖入物松手
 * （onDrop）转发。paths 为 UDMF 记录反解出的真实路径（ArkTS 侧
 * fileUri.FileUri(uri).path）。Rust 侧先合成 CursorMoved（松手坐标先进
 * pointer.mouse，逐 path 的 DroppedFile 落点精确）再逐 path 发 DroppedFile
 * （上游多文件多次发语义）。路径动态分配读取（无 4096 截断）。
 */
static napi_value DragDrop(napi_env env, napi_callback_info info)
{
    size_t argc = 4;
    napi_value args[4] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 4 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    double x = 0.0;
    double y = 0.0;
    bool isArray = false;
    if (napi_get_value_double(env, args[2], &x) != napi_ok ||
        napi_get_value_double(env, args[3], &y) != napi_ok ||
        napi_is_array(env, args[1], &isArray) != napi_ok || !isArray) {
        napi_throw_error(env, nullptr, "dragDrop requires (slot, paths: string[], x: number, y: number)");
        return nullptr;
    }
    uint32_t count = 0;
    napi_get_array_length(env, args[1], &count);
    std::vector<std::string> storage;
    storage.reserve(count);
    for (uint32_t i = 0; i < count; i++) {
        napi_value item = nullptr;
        size_t len = 0;
        if (napi_get_element(env, args[1], i, &item) != napi_ok ||
            napi_get_value_string_utf8(env, item, nullptr, 0, &len) != napi_ok) {
            continue; // 单条读不出（非 string 等）跳过，不阻断整批
        }
        std::vector<char> buf(len + 1);
        napi_get_value_string_utf8(env, item, buf.data(), buf.size(), nullptr);
        storage.emplace_back(buf.data());
    }
    std::vector<const char *> pointers;
    pointers.reserve(storage.size());
    for (const std::string &path : storage) {
        pointers.push_back(path.c_str());
    }
    OH_LOG_INFO(LOG_APP, "dragDrop slot=%{public}u count=%{public}zu x=%{public}.1f y=%{public}.1f", slot,
                pointers.size(), x, y);
    winc_ohos_drag_drop(slot, x, y, pointers.data(), static_cast<uint32_t>(pointers.size()));
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * ===================== 实例槽管理（P4-A multiton，v11） =====================
 */

/*
 * claimSlot() -> number：预占实例槽（EntryAbility onCreate 调用，先于页面
 * 加载——槽号经 LocalStorage 传给 Index；XComponent id `winc_surface_<N>`
 * 携带同槽号，注册时绑定）。返回槽位号 0..7；表满返回 -1（调用方渲染上限
 * 提示并跳过 native init）。
 */
static napi_value ClaimSlot(napi_env env, napi_callback_info info)
{
    (void)info;
    const uint32_t slot = WincClaimSlot();
    napi_value result = nullptr;
    napi_create_int32(env, slot >= WINC_MAX_SLOTS ? -1 : static_cast<int32_t>(slot), &result);
    return result;
}

/*
 * releaseSlot(slot) -> number：显式释放 xcomp.cpp 槽表的实例槽（ArkTS
 * onDestroy 调用）。清路由键（component 指针）、claimed 预占标记与该槽
 * surface/输入状态；重复释放幂等。返回 0 = 已释放/本就空闲；1 = slot 越界。
 */
static napi_value ReleaseSlot(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    uint32_t slot = 0;
    if (argc < 1 || !ParseSlot(env, args[0], &slot)) {
        return nullptr;
    }
    const uint32_t status = WincReleaseSlot(slot);
    napi_value result = nullptr;
    napi_create_uint32(env, status, &result);
    return result;
}

EXTERN_C_START
static napi_value Init(napi_env env, napi_value exports)
{
    // XComponent(libraryname: "entry") 加载本模块时，exports 上挂有原生组件实例。
    // multiton：每个 UIAbility 实例的模块 Init 各执行一次，各自分配一个实例槽
    // （表满拒绝注册，仅日志）。
    napi_value exportInstance = nullptr;
    OH_NativeXComponent *nativeXComponent = nullptr;
    if (napi_get_named_property(env, exports, OH_NATIVE_XCOMPONENT_OBJ, &exportInstance) == napi_ok &&
        napi_unwrap(env, exportInstance, reinterpret_cast<void **>(&nativeXComponent)) == napi_ok &&
        nativeXComponent != nullptr) {
        WincRegisterXComponent(nativeXComponent);
    }

    napi_property_descriptor desc[] = {
        {"startApp", nullptr, StartApp, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"stopApp", nullptr, StopApp, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"appRunning", nullptr, AppRunning, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"getVersion", nullptr, GetVersion, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"setStartupFolder", nullptr, SetStartupFolder, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"takePickRequest", nullptr, TakePickRequest, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"pickResult", nullptr, PickResult, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"pickFailed", nullptr, PickFailed, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"takeOpenRequest", nullptr, TakeOpenRequest, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"fsProbe", nullptr, FsProbe, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"activateUri", nullptr, ActivateUri, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"imeAllowed", nullptr, ImeAllowed, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"takeImeCursorArea", nullptr, TakeImeCursorArea, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"imeCommit", nullptr, ImeCommit, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"imeDeleteLeft", nullptr, ImeDeleteLeft, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"imeEnter", nullptr, ImeEnter, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"dragHover", nullptr, DragHover, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"dragLeave", nullptr, DragLeave, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"dragDrop", nullptr, DragDrop, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"releaseSlot", nullptr, ReleaseSlot, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"claimSlot", nullptr, ClaimSlot, nullptr, nullptr, nullptr, napi_default, nullptr},
    };
    napi_define_properties(env, exports, sizeof(desc) / sizeof(desc[0]), desc);
    return exports;
}
EXTERN_C_END

static napi_module demoModule = {
    .nm_version = 1,
    .nm_flags = 0,
    .nm_filename = nullptr,
    .nm_register_func = Init,
    .nm_modname = "entry",
    .nm_priv = ((void *)0),
    .reserved = {0},
};

extern "C" __attribute__((constructor)) void RegisterEntryModule(void)
{
    napi_module_register(&demoModule);
}
