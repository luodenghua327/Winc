cmake_minimum_required(VERSION 3.5.0)
project(MyApplication)

set(NATIVERENDER_ROOT_PATH ${CMAKE_CURRENT_SOURCE_DIR})

if(DEFINED PACKAGE_FIND_FILE)
    include(${PACKAGE_FIND_FILE})
endif()

include_directories(${NATIVERENDER_ROOT_PATH})

# 输出目录兜底（hvigor 正常会传入 CMAKE_LIBRARY_OUTPUT_DIRECTORY = entry/libs/<abi>）
if(NOT CMAKE_LIBRARY_OUTPUT_DIRECTORY)
    if(OHOS_ARCH STREQUAL "x86_64")
        set(CMAKE_LIBRARY_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/libs/x86_64)
    else()
        set(CMAKE_LIBRARY_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/libs/arm64-v8a)
    endif()
endif()

# ---------------------------------------------------------------------------
# winc-ohos（Rust cdylib）交叉构建集成 — P0 Spike M2
# Windows 上用 rustup 的 cargo + OHOS NDK clang 交叉编译 OHOS target。
# 链接器配置见 winc-ohos/.cargo/config.toml（M1 已验证）。
# 2026-12-05：按 hvigor 传入的 OHOS_ARCH 选择 rust triple（arm64-v8a→aarch64、
# x86_64→x86_64），同一 HAP 双 ABI，模拟器（x86_64）与真机（arm64）共用产物。
# ---------------------------------------------------------------------------
find_program(CARGO_EXE cargo HINTS "$ENV{USERPROFILE}/.cargo/bin")
if(NOT CARGO_EXE)
    message(FATAL_ERROR "cargo not found: looked in PATH and %USERPROFILE%\\.cargo\\bin")
endif()

if(OHOS_ARCH STREQUAL "x86_64")
    set(RUST_TARGET x86_64-unknown-linux-ohos)
else()
    set(RUST_TARGET aarch64-unknown-linux-ohos)
endif()

set(WINCOHOS_DIR ${NATIVERENDER_ROOT_PATH}/winc-ohos)
set(WINCOHOS_SO ${WINCOHOS_DIR}/target/${RUST_TARGET}/release/libwinc_ohos.so)
set(WINCOHOS_OUT ${CMAKE_LIBRARY_OUTPUT_DIRECTORY}/libwinc_ohos.so)

# 帧呈现/事件桥自 P1 起改由 winc-app（Rust）驱动；cargo 增量 no-op 约 1~2s，
# 始终执行避免「Rust 传递依赖已改但 lib.rs/Cargo.toml 未改 → 旧 .so」的陈旧产物问题
# （P0 版按 lib.rs/Cargo.toml 做 OUTPUT 依赖，P1 调试期改为常跑）。
add_custom_target(winc-ohos-cargo ALL
    COMMAND ${CARGO_EXE} build --target ${RUST_TARGET} --release
    WORKING_DIRECTORY ${WINCOHOS_DIR}
    COMMENT "Building winc-ohos Rust cdylib (${RUST_TARGET}, release)"
    VERBATIM
)

# 暂存规则（2026-12-05 x86_64 双 ABI 修复）：libentry.so 链接输入是 IMPORTED 的
# ${WINCOHOS_OUT}，ninja 图校验要求该文件「存在或有规则产出」——此前 arm64 靠历史
# 产物在场侥幸通过，x86_64 obj 目录为空即报 "missing and no known rule to make it"。
# 本规则声明 OUTPUT 使图闭合；cargo 产物更新（mtime 变化）后自动重拷，常跑语义不变。
# 注意：DEPENDS ${WINCOHOS_SO} 意味着全新环境需先手工跑一次 cargo（或由本 target
# 首跑产出）——内部验证工程可接受。
add_custom_command(
    OUTPUT ${WINCOHOS_OUT}
    COMMAND ${CMAKE_COMMAND} -E copy_if_different ${WINCOHOS_SO} ${WINCOHOS_OUT}
    DEPENDS winc-ohos-cargo ${WINCOHOS_SO}
    COMMENT "Staging libwinc_ohos.so -> ${WINCOHOS_OUT}"
    VERBATIM
)
add_custom_target(stage-winc-ohos ALL DEPENDS ${WINCOHOS_OUT})

add_library(winc_ohos SHARED IMPORTED)
set_target_properties(winc_ohos PROPERTIES IMPORTED_LOCATION ${WINCOHOS_OUT})

# ---------------------------------------------------------------------------
# libentry.so：C++ NAPI 桥接层（napi_init.cpp）+ XComponent 渲染桥（xcomp.cpp）
# ---------------------------------------------------------------------------
add_library(entry SHARED napi_init.cpp xcomp.cpp)
add_dependencies(entry winc-ohos-cargo stage-winc-ohos)
target_link_libraries(entry PUBLIC
    libace_napi.z.so
    libace_ndk.z.so
    libnative_window.so
    libnative_buffer.so
    libhilog_ndk.z.so
    libohfileshare.so
    winc_ohos
)
