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
//!   ArkTS dataPreferences 持久化；原生现场优先，无现场时才消费）；
//! - [`put_open_request`]/[`poll_open_request`]：系统打开桥（P3 系统集成批）——
//!   `system.rs` 的 `open_url`/`open_with_default_app`/`reveal_in_file_manager`/
//!   `open_in_browser` 在 ohos 上没有 xdg-open 可 spawn（ENOENT），改为入队由
//!   ArkTS 轮询后经 `UIAbilityContext.openLink`（链接）或 `startAbility`
//!   （`ohos.want.action.viewData`，文件/目录）分派。单向 fire-and-forget：
//!   无结果回投，入队即 `Ok`，真实成败由 ArkTS 侧 hilog/提示承接。
//!
//! ## 实例槽位（P4-A multiton，ABI v11 Step 2）
//!
//! 同进程多实例（每 OS 窗口/UIAbility 一个），每槽一套完整请求槽/兜底槽/打开队列
//! （`[MAX_SLOTS]` 数组静态）。调用方分两侧：
//!
//! - **胶水侧**（winc-ohos，C ABI 线程）：带显式 `slot` 首参（`poll_pick_request`/
//!   `pick_result`/`pick_failed`/`put_startup_folder`/`poll_open_request`），越界静默
//!   丢弃（返回 `None`/无操作）；
//! - **app 侧**（winc-app 槽位线程）：按线程槽寻址（`put_pick_request`/
//!   `take_startup_folder`/`put_open_request`）——winc-ohos 派生线程时先
//!   [`set_current_slot`] 设定线程槽（本模块与 winit-ohos 各一个 thread-local，
//!   胶水层双注册），线程上的所有 app 侧调用自然落在自己的槽。

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::app::UserEvent;
use crate::app::workspace::files::Pick;
use crate::winc::WindowProxy;

/// 实例槽上限。与 xcomp.h 的 `WINC_MAX_SLOTS`、winit-ohos 的 `MAX_SLOTS`、
/// winc-ohos 的 `MAX_SLOTS` 一致（四处手工同步）。
pub const MAX_SLOTS: usize = 8;

fn valid_slot(slot: u32) -> bool {
    (slot as usize) < MAX_SLOTS
}

// 本线程的实例槽（P4-A multiton，Step 2）。默认 0：单实例与宿主测试无需设置。
thread_local! {
    static CURRENT_SLOT: Cell<u32> = const { Cell::new(0) };
}

/// 设置当前线程的实例槽（winc-ohos 派生 winc-app 线程时调用；本模块与
/// winit-ohos 各一个 thread-local，胶水层双注册）。越界拒绝且不改动，返回
/// `false`。
pub fn set_current_slot(slot: u32) -> bool {
    if !valid_slot(slot) {
        return false;
    }
    CURRENT_SLOT.set(slot);
    true
}

/// 当前线程的实例槽（默认 0）。
pub fn current_slot() -> u32 {
    CURRENT_SLOT.get()
}

/// app 侧调用的槽位下标（线程槽）。
fn app_slot() -> usize {
    CURRENT_SLOT.get() as usize
}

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

/// 每槽待 ArkTS 处理的面板请求；同一槽同一时刻至多一个（面板由界面动作触发）。
/// （P4-A Step 2：全局单份改 `[MAX_SLOTS]` 数组，每槽隔离。）
static PICK_REQUESTS: [Mutex<Option<PickRequest>>; MAX_SLOTS] =
    [const { Mutex::new(None) }; MAX_SLOTS];
/// 每槽的最近授权工作区（ArkTS dataPreferences 记录；`run()` 启动时消费一次，
/// T016）。
static STARTUP_FOLDERS: [Mutex<Option<PathBuf>>; MAX_SLOTS] =
    [const { Mutex::new(None) }; MAX_SLOTS];

/// 把一次面板请求入槽（`App::pick` 的 ohos 分支，仅本 crate 调用——files.rs；
/// `proxy` 是发起窗口自己的代理）。按**线程槽**寻址（app 侧）。
pub(crate) fn put_pick_request(pick: Pick, panel: PickPanel, name: String, proxy: WindowProxy) {
    *locked(&PICK_REQUESTS[app_slot()]) = Some(PickRequest { pick, panel, name, proxy, polled: false });
}

/// 轮询待处理的面板请求（胶水层 `winc_ohos_take_pick_request`，**显式 slot**）。
///
/// 只读出面板形态与建议文件名，**不消费请求**——回投（`pick_result`/`pick_failed`）
/// 仍需要槽里的 `pick` 与窗口代理；若此处取走，回投时槽已空，结果会被静默丢弃。
/// 同一请求只上报一次（`polled` 标记）；无待处理（或已上报过/槽位越界）时为 `None`。
pub fn poll_pick_request(slot: u32) -> Option<(PickPanel, String)> {
    if !valid_slot(slot) {
        return None;
    }
    let mut request_slot = locked(&PICK_REQUESTS[slot as usize]);
    let request = request_slot.as_mut()?;
    if request.polled {
        return None;
    }
    request.polled = true;
    Some((request.panel, request.name.clone()))
}

/// 回投选择结果（胶水层 `winc_ohos_pick_result`；消费请求，**显式 slot**）；
/// `path` 为 `None` 表示用户取消。
pub fn pick_result(slot: u32, path: Option<PathBuf>) {
    if !valid_slot(slot) {
        return;
    }
    let Some(request) = locked(&PICK_REQUESTS[slot as usize]).take() else { return };
    let _ = request.proxy.send_event(UserEvent::Picked(request.pick, path));
}

/// 回投失败与原因（胶水层 `winc_ohos_pick_failed`；消费请求，**显式 slot**）。
///
/// `UserEvent::PickFailed` 是桌面门户平台的变体（`all(unix, not(macos))`，ohos 设备端
/// 成立）；宿主测试（Windows）没有该变体，只验证出槽语义，不回投。
pub fn pick_failed(slot: u32, error: String) {
    if !valid_slot(slot) {
        return;
    }
    let Some(request) = locked(&PICK_REQUESTS[slot as usize]).take() else { return };
    #[cfg(all(unix, not(target_os = "macos")))]
    let _ = request
        .proxy
        .send_event(UserEvent::PickFailed(request.pick, Some(error)));
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    drop((request.pick, error));
}

/// 记录最近授权工作区（胶水层在 `winc_ohos_start_app` 之前调用，T016，
/// **显式 slot**）。
pub fn put_startup_folder(slot: u32, path: PathBuf) {
    if !valid_slot(slot) {
        return;
    }
    *locked(&STARTUP_FOLDERS[slot as usize]) = Some(path);
}

/// 取走最近授权工作区（`run()` 兜底恢复时消费一次，T016）。按**线程槽**寻址
/// （app 侧）。
pub fn take_startup_folder() -> Option<PathBuf> {
    locked(&STARTUP_FOLDERS[app_slot()]).take()
}

/// 系统打开请求的形态：ArkTS 侧的分派依据（render_bridge.h：0=链接、1=文件、
/// 2=定位、3=新窗口）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    /// 用系统默认应用打开链接（http/https/mailto → 浏览器/邮件应用）。
    Url,
    /// 用系统默认应用打开本地文件（`ohos.want.action.viewData`）。
    File,
    /// 在系统文件管理器中显示（打开所在目录；目标传原文件路径，父目录由 ArkTS 推导）。
    Reveal,
    /// 新开一个应用窗口（multiton 新 UIAbility 实例；target 为新窗口的工作区
    /// 路径，经 want `parameters.workspace` 传入，新实例启动后
    /// `setStartupFolder` 既有路径复用）。P4-A Step 3 仅入口预留：入队通道
    /// （[`put_open_request`]）与 ArkTS 分派已就绪，菜单/拖出标签的调用方接
    /// 入留后续批。
    NewWindow,
}

impl OpenKind {
    /// C ABI 的形态编码（render_bridge.h）。
    pub fn code(self) -> u32 {
        match self {
            OpenKind::Url => 0,
            OpenKind::File => 1,
            OpenKind::Reveal => 2,
            OpenKind::NewWindow => 3,
        }
    }
}

/// 打开请求队列的最大长度（个）。
///
/// ArkTS ~300ms 轮询一条，正常消费速度远高于产生速度；上限只是轮询停摆时的兜底，
/// 超出时丢弃最旧的请求（静默——本模块在宿主测试下编译，不引 hilog 依赖）。
const OPEN_QUEUE_CAP: usize = 16;

/// 每槽待 ArkTS 处理的系统打开请求（FIFO；见模块文档的"系统打开桥"段）。
/// （P4-A Step 2：全局单份改 `[MAX_SLOTS]` 数组，每槽隔离。）
static OPEN_REQUESTS: [Mutex<VecDeque<(OpenKind, String)>>; MAX_SLOTS] =
    [const { Mutex::new(VecDeque::new()) }; MAX_SLOTS];

/// 把一次系统打开请求入队（`system.rs` 四个入口的 ohos 分支，仅本 crate 调用）。
/// 按**线程槽**寻址（app 侧）。
pub(crate) fn put_open_request(kind: OpenKind, target: String) {
    let mut queue = locked(&OPEN_REQUESTS[app_slot()]);
    if queue.len() >= OPEN_QUEUE_CAP {
        queue.pop_front();
    }
    queue.push_back((kind, target));
}

/// 弹出最早的待处理打开请求（胶水层 `winc_ohos_take_open_request`，每次一条，
/// **显式 slot**；越界为 `None`）。
pub fn poll_open_request(slot: u32) -> Option<(OpenKind, String)> {
    if !valid_slot(slot) {
        return None;
    }
    locked(&OPEN_REQUESTS[slot as usize]).pop_front()
}

/// 中毒的锁不致命：槽里的请求可能不完整，但结构本身仍可用。
fn locked<T>(slot: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use winit::event_loop::EventLoop;

    use super::*;
    use crate::winc::Envelope;

    /// 测试用的窗口代理：真实事件循环代理（事件投进去无人消费，仅验证不 panic）。
    ///
    /// winit 每进程只允许创建一个事件循环（再次创建报 `RecreationAttempt`），
    /// 故本模块只在 [`pick_slot_lifecycle`] 里调用一次；Windows 测试线程不是主
    /// 线程，构建时放开 `with_any_thread`。
    fn test_proxy() -> WindowProxy {
        let mut builder = EventLoop::<Envelope>::with_user_event();
        #[cfg(windows)]
        {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            builder.with_any_thread(true);
        }
        WindowProxy::for_test(builder.build().unwrap().create_proxy())
    }

    /// 面板请求槽的完整生命周期（winc/PATCHES.md 测试批次钉住）：
    ///
    /// 1. 空槽上轮询/回投都是无操作（胶水层先于面板动作轮询、结果重复到达不 panic）；
    /// 2. 同一请求只上报一次（`polled` 标记），成功回投消费整个请求，重复回投无操作；
    /// 3. 保存面板带建议文件名（ArkTS `DocumentSaveOptions`）；失败回投同样消费请求；
    /// 4. 中毒的锁不致命：持锁 panic 后 [`locked`] 经 `into_inner` 恢复，槽仍可用；
    /// 5. 回投后槽可再次入槽，新请求重新上报一次。
    #[test]
    fn pick_slot_lifecycle() {
        let proxy = test_proxy();
        // 1. 空槽。
        assert_eq!(poll_pick_request(0), None);
        pick_result(0, None);
        pick_failed(0, "槽上无请求".into());
        assert_eq!(poll_pick_request(0), None);
        // 2. 文件面板：上报一次，回投消费。
        put_pick_request(Pick::Open, PickPanel::File, String::new(), proxy.active());
        assert_eq!(poll_pick_request(0), Some((PickPanel::File, String::new())));
        assert_eq!(poll_pick_request(0), None, "同一请求只上报一次");
        pick_result(0, Some(PathBuf::from("/data/app/a.rs")));
        assert_eq!(poll_pick_request(0), None, "回投后请求已出槽");
        pick_result(0, None);
        // 3. 保存面板（建议文件名）与失败回投。
        put_pick_request(Pick::Open, PickPanel::Save, "未命名.md".into(), proxy.active());
        assert_eq!(poll_pick_request(0), Some((PickPanel::Save, "未命名.md".into())));
        pick_failed(0, "权限不足".into());
        assert_eq!(poll_pick_request(0), None, "失败回投已消费请求");
        // 4. 中毒的锁。
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = locked(&PICK_REQUESTS[0]);
            panic!("毒化面板槽");
        }));
        assert!(poisoned.is_err());
        put_pick_request(Pick::Open, PickPanel::Folder, String::new(), proxy.active());
        assert_eq!(poll_pick_request(0), Some((PickPanel::Folder, String::new())));
        pick_result(0, None);
        // 5. 槽复用：新请求重新上报。
        put_pick_request(Pick::Open, PickPanel::File, "b.rs".into(), proxy.active());
        assert_eq!(poll_pick_request(0), Some((PickPanel::File, "b.rs".into())));
        pick_result(0, None);
        assert_eq!(poll_pick_request(0), None);
    }

    /// T016：最近授权工作区入槽一次、取走一次（ArkTS dataPreferences 兜底恢复），
    /// 取空后为 `None`，可重新入槽覆盖。
    #[test]
    fn startup_folder_taken_once() {
        put_startup_folder(0, PathBuf::from("/mnt/user/docs"));
        assert_eq!(take_startup_folder(), Some(PathBuf::from("/mnt/user/docs")));
        assert_eq!(take_startup_folder(), None, "只消费一次");
        put_startup_folder(0, PathBuf::from("/data/restore"));
        assert_eq!(take_startup_folder(), Some(PathBuf::from("/data/restore")));
    }

    /// P3 系统打开桥队列：FIFO 出队 + 容量截断（丢最旧）+ 新窗口形态编码。
    ///
    /// 单个测试函数覆盖全部行为（静态队列被同模块测试并行访问会互相干扰）：
    /// 1. 空队列出 `None`；
    /// 2. 先入先出，出尽后回 `None`；
    /// 3. 队列满（[`OPEN_QUEUE_CAP`]）后再入队丢最旧，尾部的最新请求保留；
    /// 4. [`OpenKind::NewWindow`]（P4-A Step 3）经队列往返且 `code()` 为 3
    ///    （kind=3 入口预留，调用方接入留后续批）。
    #[test]
    fn open_queue_fifo_and_cap() {
        // 0. 形态编码契约（render_bridge.h：0/1/2/3）。
        assert_eq!(OpenKind::Url.code(), 0);
        assert_eq!(OpenKind::File.code(), 1);
        assert_eq!(OpenKind::Reveal.code(), 2);
        assert_eq!(OpenKind::NewWindow.code(), 3);
        // 1. 空队列。
        assert_eq!(poll_open_request(0), None);
        // 2. FIFO。
        put_open_request(OpenKind::Url, "https://example.com".into());
        put_open_request(OpenKind::File, "/storage/Users/a.rs".into());
        assert_eq!(
            poll_open_request(0),
            Some((OpenKind::Url, "https://example.com".into()))
        );
        assert_eq!(
            poll_open_request(0),
            Some((OpenKind::File, "/storage/Users/a.rs".into()))
        );
        assert_eq!(poll_open_request(0), None, "出尽");
        // 4. 新窗口形态（kind=3）：队列往返不变形（入口预留，ArkTS 按 kind=3
        //    startAbility 新实例，target=新窗口工作区路径）。
        put_open_request(OpenKind::NewWindow, "/storage/Users/new-workspace".into());
        assert_eq!(
            poll_open_request(0),
            Some((OpenKind::NewWindow, "/storage/Users/new-workspace".into()))
        );
        assert_eq!(poll_open_request(0), None);
        // 3. 容量截断：填满后再入队，最旧的被挤掉，最新的保留在队尾。
        for index in 0..OPEN_QUEUE_CAP {
            put_open_request(OpenKind::File, format!("/f{index}"));
        }
        put_open_request(OpenKind::Reveal, "/reveal-target".into());
        assert_eq!(
            poll_open_request(0),
            Some((OpenKind::File, "/f1".into())),
            "队头的 /f0 已被挤掉"
        );
        for index in 2..OPEN_QUEUE_CAP {
            assert_eq!(poll_open_request(0), Some((OpenKind::File, format!("/f{index}"))));
        }
        assert_eq!(
            poll_open_request(0),
            Some((OpenKind::Reveal, "/reveal-target".into())),
            "最新请求保留在队尾"
        );
        assert_eq!(poll_open_request(0), None);
    }

    /// P4-A multiton（Step 2）：请求槽/兜底槽/打开队列按槽隔离；线程槽
    /// （[`set_current_slot`]/[`current_slot`]）驱动 app 侧寻址；越界槽
    /// 胶水侧静默丢弃。本测试独占槽 1（并行测试各持默认槽 0 的 thread-local，
    /// 互不触碰对方槽位的静态数组）。
    #[test]
    fn per_slot_state_is_isolated() {
        // 线程槽：越界拒绝且不改动。
        assert!(!set_current_slot(MAX_SLOTS as u32));
        assert_eq!(current_slot(), 0);
        assert!(set_current_slot(1));
        assert_eq!(current_slot(), 1);

        // 系统打开桥：app 侧（线程槽 1）入队，胶水侧显式槽 1 弹出，出尽即空。
        assert_eq!(poll_open_request(1), None);
        put_open_request(OpenKind::Url, "https://slot1.example".into());
        assert_eq!(
            poll_open_request(1),
            Some((OpenKind::Url, "https://slot1.example".into()))
        );
        assert_eq!(poll_open_request(1), None, "槽 1 出尽");

        // T016：胶水侧显式槽 1 入槽，app 侧（线程槽 1）取走一次。
        put_startup_folder(1, PathBuf::from("/slot1/docs"));
        assert_eq!(take_startup_folder(), Some(PathBuf::from("/slot1/docs")));
        assert_eq!(take_startup_folder(), None, "只消费一次");

        // 面板请求槽：app 侧（线程槽 1）入槽需窗口代理（每进程一个事件循环，
        // 见 test_proxy），此处只验证胶水侧槽 1 为空 + 越界静默丢弃（完整生命周期
        // 由 pick_slot_lifecycle 在槽 0 覆盖）。
        assert_eq!(poll_pick_request(1), None);
        pick_result(1, None);
        pick_failed(1, "越界外的槽 1 无请求".into());

        // 越界槽：胶水侧全部静默丢弃，不 panic。
        assert_eq!(poll_open_request(MAX_SLOTS as u32), None);
        assert_eq!(poll_pick_request(u32::MAX), None);
        pick_result(u32::MAX, None);
        pick_failed(u32::MAX, "越界".into());
        put_startup_folder(u32::MAX, PathBuf::from("/ignored"));
    }
}
