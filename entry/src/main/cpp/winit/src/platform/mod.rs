//! Contains traits with platform-specific methods in them.
//!
//! Only the modules corresponding to the platform you're compiling to will be available.

#[cfg(any(android_platform, docsrs))]
pub mod android;
#[cfg(any(ios_platform, docsrs))]
pub mod ios;
#[cfg(any(macos_platform, docsrs))]
pub mod macos;
// P1: no `docsrs` in this gate — the module re-exports OHOS-backend-only items that have
// no stubs for other platforms (unlike the android module's doc dummies). P1 test batch:
// also compiled under host `cargo test` on Windows, where the OHOS backend is the aliased
// `platform` (see platform_impl/mod.rs) — this keeps the injection entry points publicly
// reachable, avoiding dead_code warnings on the test build only.
#[cfg(any(ohos_platform, all(test, windows_platform)))]
pub mod ohos;
#[cfg(any(orbital_platform, docsrs))]
pub mod orbital;
#[cfg(any(x11_platform, wayland_platform, docsrs))]
pub mod startup_notify;
#[cfg(any(wayland_platform, docsrs))]
pub mod wayland;
#[cfg(any(web_platform, docsrs))]
pub mod web;
#[cfg(any(all(windows_platform, not(test)), docsrs))]
pub mod windows;
#[cfg(any(x11_platform, docsrs))]
pub mod x11;

#[cfg(any(
    windows_platform,
    macos_platform,
    android_platform,
    x11_platform,
    wayland_platform,
    ohos_platform,
    docsrs,
))]
pub mod run_on_demand;

#[cfg(any(
    windows_platform,
    macos_platform,
    android_platform,
    x11_platform,
    wayland_platform,
    ohos_platform,
    docsrs,
))]
pub mod pump_events;

#[cfg(any(
    windows_platform,
    macos_platform,
    x11_platform,
    wayland_platform,
    orbital_platform,
    ohos_platform,
    docsrs
))]
pub mod modifier_supplement;

// P1 test batch (winit/PATCHES.md): scancode translation is a host-backend concern;
// under host `cargo test` the OHOS backend is the aliased `platform` (see
// platform_impl/mod.rs), which does not export the scancode translation fns.
#[cfg(any(
    all(windows_platform, not(test)),
    macos_platform,
    x11_platform,
    wayland_platform,
    docsrs,
))]
pub mod scancode;
