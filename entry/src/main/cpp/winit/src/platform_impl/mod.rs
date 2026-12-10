use crate::monitor::{MonitorHandle as RootMonitorHandle, VideoModeHandle as RootVideoModeHandle};
use crate::window::Fullscreen as RootFullscreen;

#[cfg(android_platform)]
mod android;
#[cfg(ios_platform)]
mod ios;
#[cfg(any(x11_platform, wayland_platform))]
mod linux;
#[cfg(macos_platform)]
mod macos;
#[cfg(orbital_platform)]
mod orbital;
// P1 test batch (winit/PATCHES.md): the OHOS backend is pure std (no OHOS SDK types),
// so host `cargo test` on Windows compiles it AND aliases it as the active `platform`
// below -- the root wrapper types (event::DeviceId, window::WindowId, KeyEventExtra,
// CustomCursor, ...) bind to `platform_impl::platform`, so a backend compiled as a
// side module next to another active backend cannot type-check. The windows backend
// and its extension modules are cfg'd out under `test` for the same reason. Only the
// test cfg changes; normal host builds and the aarch64-ohos target are unaffected.
#[cfg(any(ohos_platform, all(test, windows_platform)))]
mod ohos;
#[cfg(web_platform)]
mod web;
#[cfg(all(windows_platform, not(test)))]
mod windows;

#[cfg(android_platform)]
use android as platform;
#[cfg(ios_platform)]
use ios as platform;
#[cfg(any(x11_platform, wayland_platform))]
use linux as platform;
#[cfg(macos_platform)]
use macos as platform;
#[cfg(orbital_platform)]
use orbital as platform;
#[cfg(ohos_platform)]
use ohos as platform;
// P1 test batch: see the comment on `mod ohos` above.
#[cfg(all(test, windows_platform))]
use ohos as platform;
#[cfg(web_platform)]
use web as platform;
#[cfg(all(windows_platform, not(test)))]
use windows as platform;

pub use self::platform::*;

/// Helper for converting between platform-specific and generic
/// [`VideoModeHandle`]/[`MonitorHandle`]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fullscreen {
    Exclusive(VideoModeHandle),
    Borderless(Option<MonitorHandle>),
}

impl From<RootFullscreen> for Fullscreen {
    fn from(f: RootFullscreen) -> Self {
        match f {
            RootFullscreen::Exclusive(mode) => Self::Exclusive(mode.video_mode),
            RootFullscreen::Borderless(Some(handle)) => Self::Borderless(Some(handle.inner)),
            RootFullscreen::Borderless(None) => Self::Borderless(None),
        }
    }
}

impl From<Fullscreen> for RootFullscreen {
    fn from(f: Fullscreen) -> Self {
        match f {
            Fullscreen::Exclusive(video_mode) => {
                Self::Exclusive(RootVideoModeHandle { video_mode })
            },
            Fullscreen::Borderless(Some(inner)) => {
                Self::Borderless(Some(RootMonitorHandle { inner }))
            },
            Fullscreen::Borderless(None) => Self::Borderless(None),
        }
    }
}

#[cfg(all(
    not(ios_platform),
    not(windows_platform),
    not(macos_platform),
    not(android_platform),
    not(x11_platform),
    not(wayland_platform),
    not(web_platform),
    not(orbital_platform),
    not(ohos_platform),
))]
compile_error!("The platform you're compiling for is not supported by winit");
