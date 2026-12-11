/*
 * napi_init.cpp — libentry.so 的 NAPI 模块入口（P1）。
 * 导出：startApp(density, filesDir) / stopApp() / appRunning() / getVersion() /
 *       setStartupFolder(path) / takePickRequest() / pickResult(path|null) / pickFailed(message) /
 *       fsProbe(path)（T017 诊断：stat + read_dir）/ activateUri(uri)（T016/T017）/
 *       imeAllowed() / takeImeCursorArea()（T024 IME 桥轮询）/
 *       imeCommit(text) / imeDeleteLeft(count)（T024 框架通道回向注入）/
 *       dragHover(x, y) / dragLeave() / dragDrop(paths, x, y)（P4-B 拖放桥转发）。
 * XComponent 回调注册委托给 xcomp.cpp；Rust 调用见 render_bridge.h（v10）。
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
 * startApp(density: number, filesDir: string) -> number
 * - density：display.densityPixels（鼠标 vp 坐标 → 物理像素换算）
 * - filesDir：ArkTS context.filesDir（作为 HOME：配置/状态/最近列表落应用沙箱）
 * 启动时序（render_bridge.h v5）：set_env → set_present_fn → start_app
 * 返回 0 = 已启动/运行中；1 = winc-app 线程已结束；2 = 派生失败；100+ = 参数错误
 */
static napi_value StartApp(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 2) {
        napi_throw_error(env, nullptr, "startApp requires 2 arguments (density, filesDir)");
        return nullptr;
    }

    double density = 1.0;
    if (napi_get_value_double(env, args[0], &density) != napi_ok || density <= 0.0) {
        napi_throw_error(env, nullptr, "startApp: density must be a positive number");
        return nullptr;
    }

    char filesDir[4096] = {0};
    size_t len = 0;
    if (napi_get_value_string_utf8(env, args[1], filesDir, sizeof(filesDir), &len) != napi_ok || len == 0) {
        napi_throw_error(env, nullptr, "startApp: filesDir must be a non-empty string");
        return nullptr;
    }

    WincSetScale(density);
    // HOME 落应用沙箱 filesDir：winc-config 的配置/状态/备份都在其下
    winc_ohos_set_env("HOME", filesDir);
    // 整帧呈现回调（xcomp.cpp）：draw() 快照 → OHNativeWindow
    winc_ohos_set_present_fn(WincPresentFrame);
    const int32_t status = winc_ohos_start_app();
    OH_LOG_INFO(LOG_APP, "startApp density=%{public}.2f filesDir=%{public}s status=%{public}d", density, filesDir,
                status);

    napi_value result = nullptr;
    napi_create_int32(env, status, &result);
    return result;
}

/* stopApp() -> number：请求关闭（注入 CloseRequested，winc-app 关闭全部窗口后事件循环自然退出） */
static napi_value StopApp(napi_env env, napi_callback_info info)
{
    winc_ohos_close_requested();
    napi_value result = nullptr;
    napi_create_uint32(env, winc_ohos_app_running(), &result);
    return result;
}

/* appRunning() -> boolean：winc-app 线程判活（诊断/看门） */
static napi_value AppRunning(napi_env env, napi_callback_info info)
{
    napi_value result = nullptr;
    napi_get_boolean(env, winc_ohos_app_running() != 0, &result);
    return result;
}

/* getVersion() -> WincStatusInfo */
static napi_value GetVersion(napi_env env, napi_callback_info info)
{
    napi_value result = nullptr;
    napi_create_object(env, &result);

    napi_value version = nullptr;
    napi_create_uint32(env, winc_ohos_version(), &version);
    napi_set_named_property(env, result, "version", version);

    napi_value running = nullptr;
    napi_get_boolean(env, winc_ohos_app_running() != 0, &running);
    napi_set_named_property(env, result, "running", running);

    napi_value imeAllowed = nullptr;
    napi_get_boolean(env, winc_ohos_ime_allowed() != 0, &imeAllowed);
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

/* setStartupFolder(path: string) -> number：最近授权工作区（T016，须在 startApp 之前调用） */
static napi_value SetStartupFolder(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 1) {
        napi_throw_error(env, nullptr, "setStartupFolder requires 1 argument (path)");
        return nullptr;
    }
    char path[4096] = {0};
    size_t len = 0;
    if (napi_get_value_string_utf8(env, args[0], path, sizeof(path), &len) != napi_ok) {
        napi_throw_error(env, nullptr, "setStartupFolder: path must be a string");
        return nullptr;
    }
    const int32_t status = winc_ohos_set_startup_folder(len > 0 ? path : nullptr);
    OH_LOG_INFO(LOG_APP, "setStartupFolder path=%{public}s status=%{public}d", path, status);
    return Int32Value(env, status);
}

/*
 * takePickRequest() -> WincPickRequest | null
 * - panel: 0=选文件 1=选目录 2=保存；name: 保存面板的建议文件名
 * - null = 无待处理请求（ArkTS 定时轮询，~300ms）
 */
static napi_value TakePickRequest(napi_env env, napi_callback_info info)
{
    uint32_t panel = 0;
    char name[4096] = {0};
    if (winc_ohos_take_pick_request(&panel, name, sizeof(name)) == 0) {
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
 * pickResult(path: string | null) -> number：回投选择结果。
 * - path = fileUri.FileUri(uri).path 转出的真实路径；null/空串 = 用户取消
 */
static napi_value PickResult(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    napi_valuetype type = napi_undefined;
    const bool hasPath = argc >= 1 && napi_typeof(env, args[0], &type) == napi_ok && type == napi_string;
    if (argc >= 1 && !hasPath) {
        // 有参数但不是 string/null/undefined：参数错误（null/undefined 走取消）
        if (type != napi_null && type != napi_undefined) {
            napi_throw_error(env, nullptr, "pickResult: path must be a string or null");
            return nullptr;
        }
    }
    if (!hasPath) {
        winc_ohos_pick_result(nullptr);
        return Int32Value(env, 0);
    }
    char path[4096] = {0};
    if (napi_get_value_string_utf8(env, args[0], path, sizeof(path), nullptr) != napi_ok) {
        // 读不出字符串按取消处理，保证回投必达（请求不能悬空）
        winc_ohos_pick_result(nullptr);
        return Int32Value(env, 0);
    }
    OH_LOG_INFO(LOG_APP, "pickResult path=%{public}s", path);
    winc_ohos_pick_result(path);
    return Int32Value(env, 0);
}

/* pickFailed(message: string) -> number：回投失败与原因（Picker 异常/降级路径） */
static napi_value PickFailed(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    char message[4096] = {0};
    if (argc >= 1) {
        napi_valuetype type = napi_undefined;
        if (napi_typeof(env, args[0], &type) != napi_ok || type != napi_string) {
            napi_throw_error(env, nullptr, "pickFailed: message must be a string");
            return nullptr;
        }
        napi_get_value_string_utf8(env, args[0], message, sizeof(message), nullptr);
    }
    OH_LOG_INFO(LOG_APP, "pickFailed message=%{public}s", message);
    winc_ohos_pick_failed(message);
    return Int32Value(env, 0);
}

/*
 * ===================== 系统打开桥（P3 系统集成批） =====================
 */

/*
 * takeOpenRequest() -> WincOpenRequest | null
 * - kind: 0=链接（openLink/默认应用） 1=文件（viewData 默认应用） 2=定位（文件管理器）
 * - target: URL 或本地路径（定位时为原文件路径，父目录由 ArkTS 推导）
 * - null = 无待处理请求（ArkTS 定时轮询，~300ms；一次一条，取出即消费）
 */
static napi_value TakeOpenRequest(napi_env env, napi_callback_info info)
{
    uint32_t kind = 0;
    char target[4096] = {0};
    if (winc_ohos_take_open_request(&kind, target, sizeof(target)) == 0) {
        napi_value result = nullptr;
        napi_get_null(env, &result);
        return result;
    }
    OH_LOG_INFO(LOG_APP, "takeOpenRequest kind=%{public}u target=%{public}s", kind, target);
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

/* imeAllowed() -> boolean：winc-app 当前是否允许 IME 输入（takes_text 门控）。
 * ArkTS ~250ms 轮询：true 且未挂载 → attach；false 且已挂载 → detach。 */
static napi_value ImeAllowed(napi_env env, napi_callback_info info)
{
    napi_value result = nullptr;
    napi_get_boolean(env, winc_ohos_ime_allowed() != 0, &result);
    return result;
}

/*
 * takeImeCursorArea() -> [x, y, w, h] | null：一次性取走 winc-app 经
 * Window::set_ime_cursor_area 上报的光标区（窗口相对物理像素）；
 * null = 自上次消费后无新上报（winc 侧按区域变化去重）。
 * ArkTS 叠加窗口偏移（windowProperties.rect）换算 CursorInfo
 * （屏幕绝对物理像素）后 updateCursor 锚定候选窗。
 */
static napi_value TakeImeCursorArea(napi_env env, napi_callback_info info)
{
    double area[4] = {0.0, 0.0, 0.0, 0.0};
    if (winc_ohos_take_ime_cursor_area(area) == 0) {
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
 * imeCommit(text: string) -> number：框架通道 on('insertText') 提交文本 →
 * Ime::Commit 喂 winc-app 既有插入路径。返回 1 = 已注入。
 */
static napi_value ImeCommit(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    char text[4096] = {0};
    size_t len = 0;
    if (argc < 1 || napi_get_value_string_utf8(env, args[0], text, sizeof(text), &len) != napi_ok) {
        napi_throw_error(env, nullptr, "imeCommit requires 1 string argument");
        return nullptr;
    }
    OH_LOG_INFO(LOG_APP, "imeCommit text=[%{public}s] len=%{public}zu", text, len);
    napi_value result = nullptr;
    napi_create_uint32(env, winc_ohos_ime_commit(text), &result);
    return result;
}

/*
 * imeDeleteLeft(count: number) -> number：框架通道 on('deleteLeft') 退格 →
 * 合成 BACKSPACE 键对（每字符一对按下/抬起）走 winc-app 既有退格路径。
 */
static napi_value ImeDeleteLeft(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    int32_t count = 0;
    if (argc < 1 || napi_get_value_int32(env, args[0], &count) != napi_ok || count <= 0) {
        napi_throw_error(env, nullptr, "imeDeleteLeft requires 1 positive number argument");
        return nullptr;
    }
    OH_LOG_INFO(LOG_APP, "imeDeleteLeft count=%{public}d", count);
    winc_ohos_ime_delete_left(static_cast<uint32_t>(count));
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * imeEnter() -> number：框架通道 on('sendFunctionKey') 回车（T027）——框架在
 * 输入连接存活时吞掉硬件回车并以功能键回调转投；合成 ENTER（2054）键对走
 * winc-app 既有回车路径（palette 执行 / 搜索对话框运行 / 编辑器换行）。
 */
static napi_value ImeEnter(napi_env env, napi_callback_info info)
{
    OH_LOG_INFO(LOG_APP, "imeEnter");
    winc_ohos_ime_enter();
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
 * Rust（winc_ohos_drag_*，ABI v10）。坐标为物理像素窗口相对坐标（ArkTS 侧
 * vp 已乘 density）。
 */

/*
 * dragHover(x: number, y: number) -> number：拖入物经过窗口（onDragEnter/
 * onDragMove）转发。Rust 侧合成 CursorMoved（拖拽期间系统停发真实鼠标事件，
 * 持续刷新 winc-app pointer.mouse——ohos drop_point() 回退数据源）+
 * HoveredFile（开启 file_drop 的 60Hz 落点跟踪）。
 */
static napi_value DragHover(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    double x = 0.0;
    double y = 0.0;
    if (argc < 2 || napi_get_value_double(env, args[0], &x) != napi_ok ||
        napi_get_value_double(env, args[1], &y) != napi_ok) {
        napi_throw_error(env, nullptr, "dragHover requires 2 number arguments (x, y)");
        return nullptr;
    }
    winc_ohos_drag_hover(x, y);
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/* dragLeave() -> number：拖入物离开窗口/拖拽取消（onDragLeave；接收方无
 * onDragEnd）→ HoveredFileCancelled，落点高亮消失。 */
static napi_value DragLeave(napi_env env, napi_callback_info info)
{
    winc_ohos_drag_leave();
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

/*
 * dragDrop(paths: string[], x: number, y: number) -> number：拖入物松手
 * （onDrop）转发。paths 为 UDMF 记录反解出的真实路径（ArkTS 侧
 * fileUri.FileUri(uri).path）。Rust 侧先合成 CursorMoved（松手坐标先进
 * pointer.mouse，逐 path 的 DroppedFile 落点精确）再逐 path 发 DroppedFile
 * （上游多文件多次发语义）。路径动态分配读取（无 4096 截断）。
 */
static napi_value DragDrop(napi_env env, napi_callback_info info)
{
    size_t argc = 3;
    napi_value args[3] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    double x = 0.0;
    double y = 0.0;
    bool isArray = false;
    if (argc < 3 || napi_get_value_double(env, args[1], &x) != napi_ok ||
        napi_get_value_double(env, args[2], &y) != napi_ok ||
        napi_is_array(env, args[0], &isArray) != napi_ok || !isArray) {
        napi_throw_error(env, nullptr, "dragDrop requires (paths: string[], x: number, y: number)");
        return nullptr;
    }
    uint32_t count = 0;
    napi_get_array_length(env, args[0], &count);
    std::vector<std::string> storage;
    storage.reserve(count);
    for (uint32_t i = 0; i < count; i++) {
        napi_value item = nullptr;
        size_t len = 0;
        if (napi_get_element(env, args[0], i, &item) != napi_ok ||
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
    OH_LOG_INFO(LOG_APP, "dragDrop count=%{public}zu x=%{public}.1f y=%{public}.1f", pointers.size(), x, y);
    winc_ohos_drag_drop(x, y, pointers.data(), static_cast<uint32_t>(pointers.size()));
    napi_value result = nullptr;
    napi_create_uint32(env, 0, &result);
    return result;
}

EXTERN_C_START
static napi_value Init(napi_env env, napi_value exports)
{
    // XComponent(libraryname: "entry") 加载本模块时，exports 上挂有原生组件实例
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
