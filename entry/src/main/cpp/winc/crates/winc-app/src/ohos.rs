//! P1 ohos 桥接：系统文件面板由 ArkTS 侧承担（US2/US3）。
//!
//! 依赖方向：胶水层（winc-ohos cdylib）依赖本 crate，故面板请求槽与结果回投代理都放在这里，
//! 胶水层经 C ABI（render_bridge.h）读写：
//!
//! - [`put_pick_request`]：`App::pick` 的 ohos 分支把请求入槽（连同发起窗口自己的
//!   [`WindowProxy`]，结果原路回到该窗口）；
//! - [`poll_pick_request`]：ArkTS 轮询读取面板形态与建议文件名（同一请求只上报一次）；
//!   请求不消费——回投仍需要槽里的 `pick` 与代理；
//! - [`pick_result`]/[`pick_failed`]：消费请求，结果经窗口代理回投
//!   `UserEvent::Picked`/`PickFailed`，下游 `on_picked`/`save_picked` 与其他平台零差别；
//! - [`put_startup_folder`]/[`take_startup_folder`]：最近授权工作区的兜底恢复（T016，
//!   ArkTS dataPreferences 持久化；原生现场优先，无现场时才消费）。

use std::path::PathBuf;
use std::sync::Mutex;

use crate::app::UserEvent;
use crate::app::workspace::files::Pick;
use crate::winc::WindowProxy;

/// 面板形态：ArkTS `DocumentViewPicker` 的三种用法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickPanel {
    /// 选择单个文件。
    File,
    /// 选择单个目录。
    Folder,
    /// 保存文件（建议文件名随请求）。
    Save,
}

impl PickPanel {
    /// C ABI 的面板形态编码（render_bridge.h：0=文件、1=目录、2=保存）。
    pub fn code(self) -> u32 {
        match self {
            PickPanel::File => 0,
            PickPanel::Folder => 1,
            PickPanel::Save => 2,
        }
    }
}

/// 待 ArkTS 处理的面板请求。
///
/// 公有面只暴露胶水层（winc-ohos）读取的 `panel`/`name`（经 [`poll_pick_request`]）；
/// `pick`/`proxy` 为模块内部状态（结果回投用），不进入本 crate 的公共 API——避免把
/// `WindowProxy`→`Envelope`→`UserEvent` 整条链提升为公共可见（private_interfaces）。
struct PickRequest {
    /// 原始用途：结果回投时原样放回 `UserEvent::Picked`/`PickFailed`。
    pick: Pick,
    /// ArkTS 面板形态。
    pub panel: PickPanel,
    /// 保存面板的建议文件名（其余面板为空）。
    pub name: String,
    /// 结果回投用的窗口代理：请求来自哪个窗口就回到哪个窗口。
    proxy: WindowProxy,
    /// 已被胶水层轮询上报过（同一请求只上报一次；回投时整个请求出槽）。
    polled: bool,
}

/// 待 ArkTS 处理的面板请求；同一时刻至多一个（面板由界面动作触发）。
static PICK_REQUEST: Mutex<Option<PickRequest>> = const { Mutex::new(None) };
/// ArkTS dataPreferences 记录的最近授权工作区；`run()` 启动时消费一次（T016）。
static STARTUP_FOLDER: Mutex<Option<PathBuf>> = const { Mutex::new(None) };

/// 把一次面板请求入槽（`App::pick` 的 ohos 分支，仅本 crate 调用——files.rs；
/// `proxy` 是发起窗口自己的代理）。
pub(crate) fn put_pick_request(pick: Pick, panel: PickPanel, name: String, proxy: WindowProxy) {
    *locked(&PICK_REQUEST) = Some(PickRequest { pick, panel, name, proxy, polled: false });
}

/// 轮询待处理的面板请求（胶水层 `winc_ohos_take_pick_request`）。
///
/// 只读出面板形态与建议文件名，**不消费请求**——回投（`pick_result`/`pick_failed`）
/// 仍需要槽里的 `pick` 与窗口代理；若此处取走，回投时槽已空，结果会被静默丢弃。
/// 同一请求只上报一次（`polled` 标记）；无待处理（或已上报过）时为 `None`。
pub fn poll_pick_request() -> Option<(PickPanel, String)> {
    let mut slot = locked(&PICK_REQUEST);
    let request = slot.as_mut()?;
    if request.polled {
        return None;
    }
    request.polled = true;
    Some((request.panel, request.name.clone()))
}

/// 回投选择结果（胶水层 `winc_ohos_pick_result`；消费请求）；`path` 为 `None` 表示用户取消。
pub fn pick_result(path: Option<PathBuf>) {
    let Some(request) = locked(&PICK_REQUEST).take() else { return };
    let _ = request.proxy.send_event(UserEvent::Picked(request.pick, path));
}

/// 回投失败与原因（胶水层 `winc_ohos_pick_failed`；消费请求）。
pub fn pick_failed(error: String) {
    let Some(request) = locked(&PICK_REQUEST).take() else { return };
    let _ = request
        .proxy
        .send_event(UserEvent::PickFailed(request.pick, Some(error)));
}

/// 记录最近授权工作区（胶水层在 `winc_ohos_start_app` 之前调用，T016）。
pub fn put_startup_folder(path: PathBuf) {
    *locked(&STARTUP_FOLDER) = Some(path);
}

/// 取走最近授权工作区（`run()` 兜底恢复时消费一次，T016）。
pub fn take_startup_folder() -> Option<PathBuf> {
    locked(&STARTUP_FOLDER).take()
}

/// 中毒的锁不致命：槽里的请求可能不完整，但结构本身仍可用。
fn locked<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}
