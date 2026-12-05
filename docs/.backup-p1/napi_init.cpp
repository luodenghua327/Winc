/*
 * napi_init.cpp — libentry.so 的 NAPI 模块入口。
 * 导出：add（模板兼容）/ getVersion / startRender / stopRender / resetStats。
 * XComponent 回调注册委托给 xcomp.cpp；Rust 调用见 render_bridge.h。
 */
#include "napi/native_api.h"

#include "render_bridge.h"
#include "xcomp.h"

#include <ace/xcomponent/native_interface_xcomponent.h>

#include <vector>

static napi_value Add(napi_env env, napi_callback_info info)
{
    size_t argc = 2;
    napi_value args[2] = {nullptr};

    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);

    napi_valuetype valuetype0;
    napi_typeof(env, args[0], &valuetype0);

    napi_valuetype valuetype1;
    napi_typeof(env, args[1], &valuetype1);

    double value0;
    napi_get_value_double(env, args[0], &value0);

    double value1;
    napi_get_value_double(env, args[1], &value1);

    napi_value sum;
    napi_create_double(env, value0 + value1, &sum);

    return sum;
}

static napi_value GetVersion(napi_env env, napi_callback_info info)
{
    napi_value result = nullptr;
    napi_create_object(env, &result);

    napi_value version = nullptr;
    napi_create_uint32(env, winc_ohos_version(), &version);
    napi_set_named_property(env, result, "version", version);

    napi_value frames = nullptr;
    napi_create_double(env, static_cast<double>(winc_ohos_frame_count()), &frames);
    napi_set_named_property(env, result, "frames", frames);

    napi_value touches = nullptr;
    napi_create_uint32(env, winc_ohos_touch_count(), &touches);
    napi_set_named_property(env, result, "touches", touches);

    napi_value mice = nullptr;
    napi_create_uint32(env, winc_ohos_mouse_count(), &mice);
    napi_set_named_property(env, result, "mice", mice);

    napi_value rendering = nullptr;
    napi_get_boolean(env, WincIsRenderThreadRunning(), &rendering);
    napi_set_named_property(env, result, "rendering", rendering);

    return result;
}

static napi_value StartRender(napi_env env, napi_callback_info info)
{
    WincSetRenderPaused(false);
    napi_value result = nullptr;
    napi_get_undefined(env, &result);
    return result;
}

static napi_value StopRender(napi_env env, napi_callback_info info)
{
    WincSetRenderPaused(true);
    napi_value result = nullptr;
    napi_get_undefined(env, &result);
    return result;
}

static napi_value ResetStats(napi_env env, napi_callback_info info)
{
    winc_ohos_reset_stats();
    napi_value result = nullptr;
    napi_get_undefined(env, &result);
    return result;
}

static napi_value FsProbe(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 1) {
        napi_throw_error(env, nullptr, "fsProbe requires 1 argument (dir path)");
        return nullptr;
    }

    char path[4096] = {0};
    size_t pathLen = 0;
    if (napi_get_value_string_utf8(env, args[0], path, sizeof(path), &pathLen) != napi_ok) {
        napi_throw_error(env, nullptr, "fsProbe: argument must be a string");
        return nullptr;
    }

    static constexpr uint32_t REPORT_SIZE = 16 * 1024;
    std::vector<char> report(REPORT_SIZE, 0);
    uint32_t copied = winc_ohos_fs_probe(path, report.data(), REPORT_SIZE);
    if (copied == 0) {
        napi_throw_error(env, nullptr, "fsProbe: rust probe failed (null args or buffer too small)");
        return nullptr;
    }

    napi_value result = nullptr;
    napi_create_string_utf8(env, report.data(), copied, &result);
    return result;
}

/* M8-1：随包 ELF exec 实测（ArkTS 已把 rawfile 里的 hello_elf 拷到沙箱并传入路径） */
static napi_value ExecProbe(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 1) {
        napi_throw_error(env, nullptr, "execProbe requires 1 argument (elf path)");
        return nullptr;
    }

    char path[4096] = {0};
    size_t pathLen = 0;
    if (napi_get_value_string_utf8(env, args[0], path, sizeof(path), &pathLen) != napi_ok) {
        napi_throw_error(env, nullptr, "execProbe: argument must be a string");
        return nullptr;
    }

    static constexpr uint32_t REPORT_SIZE = 8 * 1024;
    std::vector<char> report(REPORT_SIZE, 0);
    uint32_t copied = winc_ohos_exec_probe(path, report.data(), REPORT_SIZE);
    if (copied == 0) {
        napi_throw_error(env, nullptr, "execProbe: rust probe failed (null args or buffer too small)");
        return nullptr;
    }

    napi_value result = nullptr;
    napi_create_string_utf8(env, report.data(), copied, &result);
    return result;
}

/* M8-2：walk 规模复测（应用私有目录，无需授权） */
static napi_value WalkScaleProbe(napi_env env, napi_callback_info info)
{
    size_t argc = 1;
    napi_value args[1] = {nullptr};
    napi_get_cb_info(env, info, &argc, args, nullptr, nullptr);
    if (argc < 1) {
        napi_throw_error(env, nullptr, "walkScaleProbe requires 1 argument (base dir path)");
        return nullptr;
    }

    char path[4096] = {0};
    size_t pathLen = 0;
    if (napi_get_value_string_utf8(env, args[0], path, sizeof(path), &pathLen) != napi_ok) {
        napi_throw_error(env, nullptr, "walkScaleProbe: argument must be a string");
        return nullptr;
    }

    static constexpr uint32_t REPORT_SIZE = 8 * 1024;
    std::vector<char> report(REPORT_SIZE, 0);
    uint32_t copied = winc_ohos_walk_scale_probe(path, report.data(), REPORT_SIZE);
    if (copied == 0) {
        napi_throw_error(env, nullptr, "walkScaleProbe: rust probe failed (null args or buffer too small)");
        return nullptr;
    }

    napi_value result = nullptr;
    napi_create_string_utf8(env, report.data(), copied, &result);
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
        {"add", nullptr, Add, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"getVersion", nullptr, GetVersion, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"startRender", nullptr, StartRender, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"stopRender", nullptr, StopRender, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"resetStats", nullptr, ResetStats, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"fsProbe", nullptr, FsProbe, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"execProbe", nullptr, ExecProbe, nullptr, nullptr, nullptr, napi_default, nullptr},
        {"walkScaleProbe", nullptr, WalkScaleProbe, nullptr, nullptr, nullptr, napi_default, nullptr},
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
