// P1：真实 Winc 编辑器壳 — 全屏 XComponent(SURFACE) 承载 Rust winc-app 渲染。
// P0 Spike 测试面板已移除（编译开关 ENABLE_DEBUG_PANEL 保留诊断位）。
// 启动链：aboutToAppear → setStartupFolder(最近工作区, T016) → startApp(density,
// filesDir) → Rust winc-app 线程；surface/键鼠/触摸/滚轮事件由 C++ xcomp.cpp
// 原生回调直注 winit OHOS 后端。
//
// 文件面板（US2，T015）：Rust App::pick 入槽（libwinc_ohos）→ 本页 ~300ms 轮询
// takePickRequest → DocumentViewPicker（目录/文件/保存）+ persistPermission +
// fileUri 转真实路径（P0 M5 真机验证链路）→ pickResult/pickFailed 回投
// UserEvent::Picked/PickFailed。回投必达：取消也回投，请求不悬空。
//
// 最近工作区（T016）：目录面板成功后存 dataPreferences；启动时读出经
// setStartupFolder 传入——仅当 winc 原生状态（HOME=filesDir 下）无上次现场时
// 兜底打开。授权持久化失败不阻断本次会话（select 的临时授权仍有效），下次启动降级重选。
//
// 系统打开桥（P3 系统集成批）：winc 侧 open_url/open_with_default_app/
// open_in_browser/reveal_in_file_manager 的 ohos 分支入队（替代 xdg-open，
// 真机 ENOENT）→ 本页 ~300ms 轮询 takeOpenRequest → kind 分派：
// 0=链接 openLink（http/https/mailto 白名单在 Rust 侧已过）；1=文件
// startAbility viewData（默认应用；URI 走 canonical 形式 fileUriOf + 临时读
// 授权 flag——v1 裸 file:// 空权威段接收方解析失败）；2=定位（PC 文件管理
// filemanager://openDirectory 深链，目录经 parameters.fileUri 传入——v1 的
// viewData 目录 URI 不匹配其技能表，弹选择框且不定位）。入队即 Ok
// （fire-and-forget，无回投），真实成败本页 hilog + toast 承接。
// 上下文取 AbilityContextStore（getHostContext 只有基类）。
//
// P4-A multiton（Step 3）：槽位由 EntryAbility onCreate claimSlot 预占，经
// LocalStorage（loadContent 共享存储）传入本页——探针批实证静态成员会被
// multiton 后实例覆盖，槽位必须随实例传递。XComponent id 携带同槽号
//（`winc_surface_<N>`），xcomp.cpp 注册时按 id 绑定该槽（component 路由）。
// kind=3 新窗口（入口预留）：dispatchOpen → startAbility 派生新 UIAbility
// 实例（launchType=multiton），target（新窗口工作区路径）经 want
// parameters.workspace 传入，新实例优先于最近工作区恢复（同进程授权已激活）。
// 槽位取不到（<0，表满或 LocalStorage 未注入）渲染上限提示并跳过全部 native init。
//
// IME 桥（US5，T024）：系统输入法框架自定义编辑通道（T023 双 spike 定论，
// plan.md D6 升级条款）。InputMethodController.attachWithUIContext 绑定本窗口为
// 输入法客户端（无编辑框依赖），on('insertText')/on('deleteLeft') →
// imeCommit/imeDeleteLeft 回注 winit（Ime::Commit / 合成 BACKSPACE）；winc 侧
// set_ime_cursor_area/set_ime_allowed 经 ~250ms 轮询（takeImeCursorArea/
// imeAllowed）取回：光标区叠加窗口偏移换算 CursorInfo（屏幕绝对物理像素）经
// updateCursor 锚定候选窗，takes_text 门控驱动 attach/detach。系统面板抢焦点会
// 静默吊销绑定（无回调，T023 实证），onPageShow 强制重建兜底。预编辑由输入法
// 自有候选面板内联显示（setPreviewText 通道本机华为输入法从不触发，平台约束）。
//
// 拖放桥（P4-B 拖放批）：native Node-API 直连真机实证不可行（registerNodeEvent
// 对 ArkTS 声明的 XComponent 节点返回 106103 ARKTS_NODE_NOT_SUPPORTED），改走
// ArkTS 通用拖放事件：XComponent 挂 onDragEnter/Move/Leave/onDrop，本页解析
// UDMF（unifiedDataChannel as File 读 uri + fileUri.FileUri(uri).path 反解，探针
// Round1-3 真机实证），经 dragHover/dragLeave/dragDrop（libentry.so，ABI v11）
// 转发进 winc-app：hover 合成 CursorMoved（拖拽期间系统停发真实鼠标事件，
// pointer.mouse 需持续刷新——ohos drop_point() 回退数据源）+ HoveredFile（开启
// file_drop 60Hz 落点跟踪）；drop 先合成 CursorMoved（落点精确）再逐 path
// DroppedFile（上游多文件多次发语义）。onDragEnd 仅拖出源组件侧触发，接收方
// 以 onDragLeave 兼作离开/取消。跨界 instanceof 不可靠（Round2 实证 Folder
// extends File 却非 File 实例），统一 as 转换 + uri 判空。
import { startApp, appRunning, getVersion, setStartupFolder, takePickRequest, pickResult,
  pickFailed, takeOpenRequest, fsProbe, activateUri, imeAllowed, takeImeCursorArea, imeCommit,
  imeDeleteLeft, imeEnter, dragHover, dragLeave, dragDrop, WincStatusInfo, WincPickRequest,
  WincOpenRequest } from 'libentry.so';
import { display, window } from '@kit.ArkUI';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { BusinessError } from '@kit.BasicServicesKit';
import { picker, fileShare, fileUri } from '@kit.CoreFileKit';
import { preferences, unifiedDataChannel } from '@kit.ArkData';
import { inputMethod } from '@kit.IMEKit';
import { Want, common, wantConstant, OpenLinkOptions } from '@kit.AbilityKit';
import { AbilityContextStore } from '../entryability/AbilityContextStore';

// P0 Spike 测试面板：默认关闭（真机诊断需要时打开）
const ENABLE_DEBUG_PANEL: boolean = false;
// 文件面板请求轮询间隔（ms）
const PICK_POLL_INTERVAL_MS: number = 300;
// 系统打开请求轮询间隔（ms，P3 系统集成批）
const OPEN_POLL_INTERVAL_MS: number = 300;
// 系统打开桥 kind 编码（render_bridge.h；与 Rust OpenKind::code 一致）
const OPEN_KIND_URL: number = 0;
const OPEN_KIND_FILE: number = 1;
const OPEN_KIND_REVEAL: number = 2;
// 新窗口（P4-A Step 3 入口预留）：multiton 新 UIAbility 实例，
// target = 新窗口工作区路径（want parameters.workspace 传入）
const OPEN_KIND_NEW_WINDOW: number = 3;
// 用默认应用查看数据的 Want action（wantConstant.ACTION_VIEW_DATA 的值；
// 常量本体 API 9 起废弃不再导出，action 字符串仍是系统标准）
const WANT_ACTION_VIEW_DATA: string = 'ohos.want.action.viewData';
// PC 文件管理的「打开目录」深链（真机 bm dump：com.huawei.hmos.filemanager
// MainAbility 注册 viewData + scheme=filemanager host=openDirectory）
const FM_OPEN_DIRECTORY_LINK: string = 'filemanager://openDirectory';
// IME 桥轮询间隔（ms）：imeAllowed 门控 + 光标区消费（T024）
const IME_POLL_INTERVAL_MS: number = 250;
// 最近授权工作区的 dataPreferences 存储
const RECENT_WORKSPACE_STORE: string = 'winc_p1';
const RECENT_WORKSPACE_KEY: string = 'recent_workspace';
const RECENT_WORKSPACE_URI_KEY: string = 'recent_workspace_uri';

@Entry
@Component
struct Index {
  @State abiVersion: string = '-';
  @State appRunningState: boolean = false;
  @State imeAllowedState: boolean = false;
  // T017：最近工作区授权失效（系统侧撤销等）的降级提示；点击提示关闭
  @State authLostNotice: boolean = false;
  // 面板互斥：Picker 弹出期间不再取新请求（同槽至多一个请求，双保险）
  private pickBusy: boolean = false;
  private pickPollTimer: number = -1;
  // 系统打开桥轮询定时器（P3）：fire-and-forget 分派，无需 busy 互斥
  // （并发 openLink/startAbility 各自独立，连点链接也只是多开几个目标）
  private openPollTimer: number = -1;
  // T024 IME 桥：框架通道控制器与挂载状态。attach/detach 由轮询驱动
  // （imeAllowed = winc takes_text 门控）；系统面板抢焦点静默吊销绑定后
  // 由 onPageShow 强制重建（先 detach 再 attach，监听器 off→on 防双投）
  private imeController: inputMethod.InputMethodController | null = null;
  private imeAttachBusy: boolean = false;
  // 预上屏事件按框架文档要求 attach 前订阅且只订一次（监听器经 detach 仍存活）
  private imePreviewSubscribed: boolean = false;
  // 最近一次 updateCursor 的光标区（去重；内容形如 "left,top,width,height"）
  private lastCursorKey: string = '';
  private imePollTimer: number = -1;
  // P2 第二批（自愈+退避）：updateCursor 失败（12800009 输入法客户端被静默吊销等）
  // 视为吊销信号——拆桥后由轮询按指数退避重挂（250ms→5s 封顶），
  // 上报成功/onPageShow 复位；吊销状态转换各只记一次日志
  private imeRevoked: boolean = false;
  private imeRevokeCount: number = 0;
  private imeRetryAfter: number = 0;
  // P4-B 拖放桥：display.densityPixels（拖放 vp 坐标 → 物理像素换算，
  // aboutToAppear 存；与 startApp 传给 xcomp.cpp WincSetScale 的同一值）
  private displayDensity: number = 1.0;
  // P4-B 拖放桥：onDragMove 高频节流（逐帧 ~8ms/120Hz），hover 转发限 ~60Hz
  //（16ms 间隔；enter 不节流立即转发）
  private dragHoverLastMs: number = 0;
  // P4-A multiton（ABI v11）：本实例的 native 槽位。EntryAbility onCreate
  // claimSlot 预占后经 LocalStorage（loadContent 共享存储）传入（探针批实证：
  // 静态 Store 会被 multiton 后实例覆盖，槽位必须随实例传递）；<0 = 表满/
  // 未注入 → 上限提示 UI，跳过 native init
  private nativeSlot: number = 0;

  aboutToAppear(): void {
    // P4-A Step 3：从 EntryAbility 经 loadContent(path, storage) 注入的共享
    // LocalStorage 取槽位与新窗口工作区（getSharedLocalStorage 模拟器/实机有效，
    // Previewer 不生效；取不到按表满处理，渲染上限提示）
    const shared: LocalStorage | undefined = this.getUIContext().getSharedLocalStorage();
    let storedSlot: number = -1;
    let startupWorkspace: string = '';
    if (shared !== undefined) {
      const slotValue: number | undefined = shared.get<number>('slot');
      if (slotValue !== undefined) {
        storedSlot = slotValue;
      }
      const workspaceValue: string | undefined = shared.get<string>('workspace');
      if (workspaceValue !== undefined) {
        startupWorkspace = workspaceValue;
      }
    }
    this.nativeSlot = storedSlot;
    hilog.info(0x0057, 'winc.p1',
      'Index slot=%{public}d workspace=%{public}s', this.nativeSlot, startupWorkspace);
    if (this.nativeSlot < 0) {
      hilog.error(0x0057, 'winc.p1', 'no instance slot (full or no shared storage), over-limit page');
      return;
    }
    // T033：getContext(this) 已废弃 → UIContext 宿主 Context（@Entry 宿主恒有
    // Context，真机冒烟验证通过；undefined 为理论分支，保守拒绝启动并留痕）
    const context: Context | undefined = this.getUIContext().getHostContext();
    if (context === undefined) {
      hilog.error(0x0057, 'winc.p1', 'aboutToAppear getHostContext undefined, abort startApp');
      return;
    }
    // densityPixels：鼠标事件坐标单位 vp → 物理像素的换算系数（xcomp.cpp WincSetScale）
    const density: number = display.getDefaultDisplaySync().densityPixels;
    // P4-B 拖放桥同源换算（DragEvent.getWindowX/Y 单位 vp）
    this.displayDensity = density;
    // P4-A Step 3：新窗口请求的工作区（kind=3 startAbility → want
    // parameters.workspace → LocalStorage）——同进程会话（菜单/拖出标签新窗口，
    // 调用方后续批接入），目录授权已在进程内激活，直接 setStartupFolder
    // 优先于最近工作区恢复（既有路径复用）
    if (startupWorkspace !== '') {
      setStartupFolder(this.nativeSlot, startupWorkspace);
      hilog.info(0x0057, 'winc.p1', 'new-window startup workspace=%{public}s', startupWorkspace);
    } else {
      // T016：最近授权工作区（无原生现场时兜底；P0 踩坑：@State/install -r 均不持久）
      const recentWorkspace: string = this.loadRecentWorkspace(context);
      const recentUri: string = this.loadRecentWorkspaceUri(context);
      if (recentWorkspace !== '') {
        // T016/T017：持久化授权只入库不生效——启动恢复前须按 URI 激活（hmmac），否则
        // 工作区树 opendir EPERM 空树。激活失败（授权被系统/用户撤销等）降级：不恢复现场。
        if (recentUri !== '') {
          const activateStatus: number = activateUri(recentUri);
          hilog.info(0x0057, 'winc.p1', 'startup activateUri status=%{public}d', activateStatus);
          if (activateStatus === 0) {
            setStartupFolder(this.nativeSlot, recentWorkspace);
          } else {
            // 撤销授权降级（spec Edge Cases）：明确提示并引导重新授权，不崩溃不静默
            this.authLostNotice = true;
            hilog.warn(0x0057, 'winc.p1',
              'recent workspace authorization lost (activate=%{public}d), prompt re-auth', activateStatus);
          }
        } else {
          // 旧版本只存了路径：按原行为恢复（树可能因授权未激活为空）
          setStartupFolder(this.nativeSlot, recentWorkspace);
        }
        // T017 诊断：应用进程内 stat + read_dir 最近工作区（空树排查）
        const entries: number = fsProbe(recentWorkspace);
        hilog.info(0x0057, 'winc.p1', 'Index fsProbe recentWorkspace entries=%{public}d', entries);
      }
    }
    // T017 诊断：P0 M5 授权目录（昨日 persistPermission 记录仍在）对照探测
    const p0Entries: number = fsProbe('/storage/Users/currentUser/1');
    hilog.info(0x007, 'winc.p1', 'Index fsProbe p0dir entries=%{public}d', p0Entries);
    // filesDir 作为 HOME：winc 配置/状态/最近列表/备份都落应用沙箱
    const status: number = startApp(this.nativeSlot, density, context.filesDir);
    hilog.info(0x0057, 'winc.p1', 'Index startApp status=%{public}d density=%{public}f slot=%{public}d',
      status, density, this.nativeSlot);
    // US2：文件面板请求轮询（winc-app 就绪前后皆可：请求入槽先于轮询只是晚一拍处理）
    this.pickPollTimer = setInterval((): void => {
      this.pollPickRequest();
    }, PICK_POLL_INTERVAL_MS);
    // P3 系统集成批：系统打开请求轮询（链接/文件/定位 → openLink/startAbility）
    this.openPollTimer = setInterval((): void => {
      this.pollOpenRequest();
    }, OPEN_POLL_INTERVAL_MS);
    // US5/T024：IME 桥轮询（门控 + 光标区；挂载在编辑区可输入时自然发生）
    this.imePollTimer = setInterval((): void => {
      this.pollImeBridge();
    }, IME_POLL_INTERVAL_MS);
    if (ENABLE_DEBUG_PANEL) {
      this.refreshStatus();
    }
  }

  aboutToDisappear(): void {
    if (this.pickPollTimer >= 0) {
      clearInterval(this.pickPollTimer);
      this.pickPollTimer = -1;
    }
    if (this.openPollTimer >= 0) {
      clearInterval(this.openPollTimer);
      this.openPollTimer = -1;
    }
    if (this.imePollTimer >= 0) {
      clearInterval(this.imePollTimer);
      this.imePollTimer = -1;
    }
    this.detachImeBridge();
  }

  // 页面显示（首次加载/后台切回/Picker 关闭后）重新把焦点交还 XComponent，
  // 保证键盘事件继续派发到原生回调；失败仅告警不阻断
  onPageShow(): void {
    try {
      this.getUIContext().getFocusController().requestFocus('winc_surface_node');
      hilog.info(0x0057, 'winc.p1', 'requestFocus winc_surface_node ok');
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'requestFocus failed: %{public}d %{public}s', err.code, err.message);
    }
    // 系统面板（文件选择器等）抢焦点会静默吊销输入法绑定（T023 实证：无任何
    // 回调可感知），页面重新显示时强制重建一次（未挂载时即首次挂载路径）
    // P2 第二批：页面重新显示是强信号，退避状态复位立即重试
    this.imeRevokeCount = 0;
    this.imeRetryAfter = 0;
    this.attachImeBridge(true);
  }

  private refreshStatus(): void {
    const info: WincStatusInfo = getVersion();
    this.abiVersion = `${info.version}`;
    this.appRunningState = info.running;
    this.imeAllowedState = info.imeAllowed;
  }

  // ===================== 最近工作区持久化（T016） =====================

  private loadRecentWorkspace(context: Context): string {
    try {
      const options: preferences.Options = { name: RECENT_WORKSPACE_STORE };
      const prefs: preferences.Preferences = preferences.getPreferencesSync(context, options);
      const stored: preferences.ValueType = prefs.getSync(RECENT_WORKSPACE_KEY, '');
      return typeof stored === 'string' ? stored : '';
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'loadRecentWorkspace failed: %{public}d %{public}s', err.code, err.message);
      return '';
    }
  }

  private async saveRecentWorkspace(context: Context, path: string, uri: string): Promise<void> {
    try {
      const options: preferences.Options = { name: RECENT_WORKSPACE_STORE };
      const prefs: preferences.Preferences = await preferences.getPreferences(context, options);
      await prefs.put(RECENT_WORKSPACE_KEY, path);
      // T016/T017：URI 一并保存——重启后需按 URI 激活持久化授权（仅存路径无法激活）
      if (uri !== '') {
        await prefs.put(RECENT_WORKSPACE_URI_KEY, uri);
      }
      await prefs.flush();
      hilog.info(0x0057, 'winc.p1', 'recent workspace saved: %{public}s uri=%{public}s', path, uri);
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'saveRecentWorkspace failed: %{public}d %{public}s', err.code, err.message);
    }
  }

  private loadRecentWorkspaceUri(context: Context): string {
    try {
      const options: preferences.Options = { name: RECENT_WORKSPACE_STORE };
      const prefs: preferences.Preferences = preferences.getPreferencesSync(context, options);
      const stored: preferences.ValueType = prefs.getSync(RECENT_WORKSPACE_URI_KEY, '');
      return typeof stored === 'string' ? stored : '';
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'loadRecentWorkspaceUri failed: %{public}d %{public}s', err.code, err.message);
      return '';
    }
  }

  // ===================== IME 桥：框架通道（US5，T024） =====================

  /**
   * 挂载/重建输入法框架绑定。`force` 为真时先解绑再挂载（系统面板抢焦点后
   * 静默吊销的重建路径）；未挂载时直接挂载。
   *
   * T023 实证的次序约束：预上屏事件（setPreviewText/finishTextPreview）按框架
   * 文档要求在 attach 前订阅且只订一次；其余事件（insertText 等）必须 attach 后
   * 订阅，且 off() 先于 on()——监听器经 detach 仍存活，重复订阅会双投。
   */
  private async attachImeBridge(force: boolean): Promise<void> {
    if (this.imeAttachBusy) {
      return;
    }
    const attached: boolean = this.imeController !== null;
    if (attached && !force) {
      return;
    }
    this.imeAttachBusy = true;
    try {
      const imc: inputMethod.InputMethodController = inputMethod.getController();
      if (attached) {
        try {
          await imc.detach();
          hilog.info(0x0057, 'winc.p1', 'IME bridge rebuild: detach ok');
        } catch (error) {
          const err = error as BusinessError;
          hilog.warn(0x0057, 'winc.p1', 'IME bridge rebuild detach failed: %{public}d %{public}s',
            err.code, err.message);
        }
        this.imeController = null;
      }
      // 预上屏观测（本机华为输入法从不触发，T023 三次实测为负；平台约束留日志）
      if (!this.imePreviewSubscribed) {
        try {
          imc.on('setPreviewText', (text: string, range: inputMethod.Range): void => {
            hilog.info(0x0057, 'winc.p1', 'IME setPreviewText [%{public}s] range=%{public}d..%{public}d',
              text, range.start, range.end);
          });
          imc.on('finishTextPreview', (): void => {
            hilog.info(0x0057, 'winc.p1', 'IME finishTextPreview');
          });
          this.imePreviewSubscribed = true;
        } catch (error) {
          const err = error as BusinessError;
          hilog.warn(0x0057, 'winc.p1', 'IME preview subscribe failed: %{public}d %{public}s',
            err.code, err.message);
        }
      }
      const textConfig: inputMethod.TextConfig = {
        inputAttribute: {
          textInputType: inputMethod.TextInputType.TEXT,
          enterKeyType: inputMethod.EnterKeyType.UNSPECIFIED
        },
        selection: { start: 0, end: 0 }
      };
      // 光标锚点（屏幕绝对物理像素）：有新上报用真值，否则省略交给首个 updateCursor
      const cursorInfo: inputMethod.CursorInfo | null = await this.takeCursorInfo();
      if (cursorInfo !== null) {
        textConfig.cursorInfo = cursorInfo;
      }
      // attachWithUIContext（API 23+）：无预绑定编辑框的窗口从 UIContext 建立客户端
      await imc.attachWithUIContext(this.getUIContext(), textConfig, { showKeyboard: false });
      // attach 成功后重挂指令事件：off() 先于 on() 防双投（T023 实证监听器跨 detach 存活）
      imc.off('insertText');
      imc.off('deleteLeft');
      imc.off('sendKeyboardStatus');
      imc.off('sendFunctionKey');
      imc.on('insertText', (text: string): void => {
        hilog.info(0x0057, 'winc.p1', 'IME insertText [%{public}s]', text);
        imeCommit(this.nativeSlot, text);
      });
      imc.on('deleteLeft', (length: number): void => {
        hilog.info(0x0057, 'winc.p1', 'IME deleteLeft length=%{public}d', length);
        imeDeleteLeft(this.nativeSlot, length);
      });
      imc.on('sendKeyboardStatus', (status: inputMethod.KeyboardStatus): void => {
        hilog.info(0x0057, 'winc.p1', 'IME sendKeyboardStatus=%{public}d', status);
      });
      imc.on('sendFunctionKey', (functionKey: inputMethod.FunctionKey): void => {
        hilog.info(0x0057, 'winc.p1', 'IME sendFunctionKey enterKeyType=%{public}d',
          functionKey.enterKeyType);
        // T027：框架在有输入连接时吞掉硬件回车并以功能键回调转投——回注合成
        // ENTER 键对，走 winc-app 既有回车路径（palette 执行 / 搜索 / 编辑器换行）。
        imeEnter(this.nativeSlot);
      });
      await imc.showTextInput();
      this.imeController = imc;
      this.lastCursorKey = '';
      hilog.info(0x0057, 'winc.p1', 'IME bridge attached (framework channel)');
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'IME bridge attach failed: %{public}d %{public}s', err.code, err.message);
      // P2 第二批：吊销期内的重挂失败同样计入退避（防 attach 失败每 250ms 循环刷日志）
      if (this.imeRevoked) {
        const backoffMs: number = Math.min(250 * Math.pow(2, this.imeRevokeCount), 5000);
        this.imeRevokeCount += 1;
        this.imeRetryAfter = Date.now() + backoffMs;
      }
    } finally {
      this.imeAttachBusy = false;
    }
  }

  /** 解绑输入法框架绑定（takes_text 门控为假/页面销毁）。监听器保留跨 detach。 */
  private async detachImeBridge(): Promise<void> {
    const imc: inputMethod.InputMethodController | null = this.imeController;
    this.imeController = null;
    this.lastCursorKey = '';
    if (imc === null) {
      return;
    }
    try {
      await imc.detach();
      hilog.info(0x0057, 'winc.p1', 'IME bridge detached');
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'IME bridge detach failed: %{public}d %{public}s', err.code, err.message);
    }
  }

  /**
   * IME 桥轮询（~250ms）：门控 + 光标区消费。
   * imeAllowed（winc takes_text）为假且已挂载 → 解绑；为真且未挂载 → 挂载；
   * 已挂载且光标区有新上报 → updateCursor 锚定候选窗（一次取走，去重）。
   */
  private pollImeBridge(): void {
    const allowed: boolean = imeAllowed(this.nativeSlot);
    if (!allowed) {
      if (this.imeController !== null && !this.imeAttachBusy) {
        this.detachImeBridge();
      }
      return;
    }
    if (this.imeController === null) {
      // P2 第二批：吊销后的重挂受退避门控（imeRetryAfter 之前的轮询静默跳过；
      // onPageShow/上报成功复位）。imeAttachBusy 时本就不重入
      if (!this.imeAttachBusy && Date.now() >= this.imeRetryAfter) {
        this.attachImeBridge(false);
      }
      return;
    }
    const imc: inputMethod.InputMethodController | null = this.imeController;
    if (imc === null) {
      return;
    }
    const area: number[] | null = takeImeCursorArea(this.nativeSlot);
    if (area === null) {
      return;
    }
    this.updateImeCursor(imc, area);
  }

  /** 光标区（窗口相对物理像素）叠加窗口偏移 → CursorInfo（屏幕绝对物理像素）。 */
  private async takeCursorInfo(): Promise<inputMethod.CursorInfo | null> {
    const area: number[] | null = takeImeCursorArea(this.nativeSlot);
    if (area === null) {
      return null;
    }
    const offset: number[] = await this.windowOffset();
    return {
      left: Math.round(offset[0] + area[0]),
      top: Math.round(offset[1] + area[1]),
      width: Math.round(area[2]),
      height: Math.round(area[3])
    };
  }

  /** updateCursor 锚定候选窗；区域未变化时不重复上报。 */
  private async updateImeCursor(imc: inputMethod.InputMethodController, area: number[]): Promise<void> {
    const offset: number[] = await this.windowOffset();
    const cursorInfo: inputMethod.CursorInfo = {
      left: Math.round(offset[0] + area[0]),
      top: Math.round(offset[1] + area[1]),
      width: Math.round(area[2]),
      height: Math.round(area[3])
    };
    const key: string = `${cursorInfo.left},${cursorInfo.top},${cursorInfo.width},${cursorInfo.height}`;
    if (key === this.lastCursorKey) {
      return;
    }
    this.lastCursorKey = key;
    imc.updateCursor(cursorInfo)
      .then((): void => {
        // P2 第二批：上报成功即吊销期结束（恢复日志只记一次）+ 退避复位
        if (this.imeRevoked) {
          hilog.info(0x0057, 'winc.p1',
            'updateCursor recovered after %{public}d failed attempt(s)', this.imeRevokeCount);
          this.imeRevoked = false;
          this.imeRevokeCount = 0;
          this.imeRetryAfter = 0;
        }
      })
      .catch((error: BusinessError): void => {
        // P2 第二批：失败（12800009 客户端被静默吊销等）视为吊销信号——拆桥 +
        // 去重键失效，由 pollImeBridge 按退避重挂；吊销转换只记一次，
        // 替代原先每 250ms 的失败刷屏
        this.imeController = null;
        this.lastCursorKey = '';
        if (!this.imeRevoked) {
          this.imeRevoked = true;
          hilog.warn(0x0057, 'winc.p1',
            'updateCursor failed (revoking IME bridge): %{public}d %{public}s', error.code, error.message);
        }
        const backoffMs: number = Math.min(250 * Math.pow(2, this.imeRevokeCount), 5000);
        this.imeRevokeCount += 1;
        this.imeRetryAfter = Date.now() + backoffMs;
      });
  }

  /** 主窗口屏幕偏移（物理像素 [left, top]；CursorInfo 语义为屏幕绝对坐标）。 */
  private async windowOffset(): Promise<number[]> {
    try {
      // T033：废弃 getContext(this) → UIContext 宿主（@Entry 恒有；undefined 理论分支按无偏移降级）
      const hostContext: Context | undefined = this.getUIContext().getHostContext();
      if (hostContext === undefined) {
        return [0, 0];
      }
      const win: window.Window = await window.getLastWindow(hostContext);
      const rect: window.Rect = win.getWindowProperties().windowRect;
      return [rect.left, rect.top];
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'windowOffset failed: %{public}d %{public}s', err.code, err.message);
      return [0, 0];
    }
  }

  // ===================== 文件面板编排（US2，T015） =====================

  private pollPickRequest(): void {
    if (this.pickBusy) {
      return;
    }
    const request: WincPickRequest | null = takePickRequest(this.nativeSlot);
    if (request === null) {
      return;
    }
    this.pickBusy = true;
    this.runPicker(request);
  }

  private async runPicker(request: WincPickRequest): Promise<void> {
    // T033：废弃 getContext(this) → UIContext 宿主；undefined 理论分支按取消回投不悬空
    const context: Context | undefined = this.getUIContext().getHostContext();
    if (context === undefined) {
      hilog.error(0x0057, 'winc.p1', 'runPicker getHostContext undefined, cancel pick');
      pickResult(this.nativeSlot, null);
      return;
    }
    try {
      if (request.panel === 1) {
        // 选目录（「打开目录…」等 Folder 类面板）：maxSelectNumber 而非 maxNumber（P0 踩坑）
        const documentPicker: picker.DocumentViewPicker = new picker.DocumentViewPicker(context);
        const options: picker.DocumentSelectOptions = new picker.DocumentSelectOptions();
        options.maxSelectNumber = 1;
        options.selectMode = picker.DocumentSelectMode.FOLDER;
        const uris: Array<string> = await documentPicker.select(options);
        if (uris.length === 0) {
          pickResult(this.nativeSlot, null);
          return;
        }
        const path: string = this.realPathOf(uris[0]);
        if (path === '') {
          pickFailed(this.nativeSlot, 'uri to path failed');
          return;
        }
        // 授权持久化：失败降级不阻断（本次会话临时授权仍有效）
        await this.persistUri(uris[0]);
        // T016：记最近授权工作区（下次启动无原生现场时兜底恢复）；URI 一并存储供激活
        this.saveRecentWorkspace(context, path, uris[0]);
        // T017 诊断：回投后立即探测（同进程 + 会话授权激活时刻）
        const probed: number = fsProbe(path);
        hilog.info(0x0057, 'winc.p1', 'runPicker fsProbe picked entries=%{public}d', probed);
        pickResult(this.nativeSlot, path);
      } else if (request.panel === 0) {
        // 选文件（「打开…」等 File 类面板）
        const documentPicker: picker.DocumentViewPicker = new picker.DocumentViewPicker(context);
        const options: picker.DocumentSelectOptions = new picker.DocumentSelectOptions();
        options.maxSelectNumber = 1;
        const uris: Array<string> = await documentPicker.select(options);
        if (uris.length === 0) {
          pickResult(this.nativeSlot, null);
          return;
        }
        const path: string = this.realPathOf(uris[0]);
        if (path === '') {
          pickFailed(this.nativeSlot, 'uri to path failed');
          return;
        }
        await this.persistUri(uris[0]);
        pickResult(this.nativeSlot, path);
      } else if (request.panel === 2) {
        // 保存（「另存为…」等 Save 类面板）：save() 返回的 uri 自带写入临时授权
        const documentPicker: picker.DocumentViewPicker = new picker.DocumentViewPicker(context);
        const saveOptions: picker.DocumentSaveOptions = new picker.DocumentSaveOptions();
        const suggested: string = request.name !== '' ? request.name : 'untitled.txt';
        saveOptions.newFileNames = [suggested];
        const uris: Array<string> = await documentPicker.save(saveOptions);
        if (uris.length === 0) {
          pickResult(this.nativeSlot, null);
          return;
        }
        const path: string = this.realPathOf(uris[0]);
        if (path === '') {
          pickFailed(this.nativeSlot, 'uri to path failed');
          return;
        }
        await this.persistUri(uris[0]);
        pickResult(this.nativeSlot, path);
      } else {
        pickFailed(this.nativeSlot, `unknown panel: ${request.panel}`);
      }
    } catch (error) {
      // 降级路径：Picker 异常也要回投，请求不悬空（winc 侧按 PickFailed 提示）
      const err = error as BusinessError;
      hilog.error(0x0057, 'winc.p1', 'runPicker failed: %{public}d %{public}s', err.code, err.message);
      pickFailed(this.nativeSlot, `${err.code}: ${err.message}`);
    } finally {
      this.pickBusy = false;
    }
  }

  /** file:// URI → 沙箱外真实路径（P0 M5 验证：PC 形态 /storage/Users/...）；失败返回空串 */
  private realPathOf(uri: string): string {
    try {
      return new fileUri.FileUri(uri).path;
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'realPathOf failed: %{public}d %{public}s', err.code, err.message);
      return '';
    }
  }

  /** 授权持久化（重启后免重选）；失败仅告警降级，不阻断 */
  private async persistUri(uri: string): Promise<void> {
    try {
      const policy: fileShare.PolicyInfo = {
        uri: uri,
        operationMode: fileShare.OperationMode.READ_MODE | fileShare.OperationMode.WRITE_MODE
      };
      await fileShare.persistPermission([policy]);
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'persistPermission degraded: %{public}d %{public}s', err.code, err.message);
    }
  }

  // ===================== 系统打开桥（P3 系统集成批） =====================

  private pollOpenRequest(): void {
    const request: WincOpenRequest | null = takeOpenRequest(this.nativeSlot);
    if (request === null) {
      return;
    }
    this.dispatchOpen(request);
  }

  /** 按请求 kind 分派：0=链接 openLink；1=文件 viewData 默认应用；2=定位推父目录；
   * 3=新窗口（multiton startAbility，want 带工作区路径）。 */
  private async dispatchOpen(request: WincOpenRequest): Promise<void> {
    // getHostContext() 只暴露基类 Context（openLink/startAbility 不可见），
    // 取 EntryAbility 注入的强类型上下文（P4-A Step 3：按本实例槽位键控，
    // multiton 多实例并存互不覆盖）
    const context: common.UIAbilityContext | null = AbilityContextStore.get(this.nativeSlot);
    if (context === null) {
      hilog.error(0x0057, 'winc.p1', 'dispatchOpen no UIAbilityContext, drop kind=%{public}d', request.kind);
      this.openFailedToast(request.target);
      return;
    }
    try {
      if (request.kind === OPEN_KIND_URL) {
        // http/https/mailto（Rust 侧 URL_SCHEMES 白名单已过滤）→ 默认应用
        await context.openLink(request.target);
      } else if (request.kind === OPEN_KIND_FILE) {
        // v1 真机教训：裸 file://<路径>（空权威段）接收方解析不了（拉对应用但打开
        // 失败）；必须走系统 canonical URI（见 fileUriOf）+ 临时读授权 flag
        await this.viewData(context, this.fileUriOf(request.target));
      } else if (request.kind === OPEN_KIND_REVEAL) {
        // v1 真机教训：viewData 目录 URI 不匹配 PC 文件管理（其 file 技能只注册
        // 压缩包类型），弹「选择打开方式」且不定位。官方入口是 filemanager://
        // openDirectory 深链（FAQ faqs-ability-116），目录经 parameters.fileUri 传入
        const parent: string = this.parentDirOf(request.target);
        const dirUri: string = this.fileUriOf(parent !== '' ? parent : request.target);
        const options: OpenLinkOptions = {
          appLinkingOnly: false,
          parameters: { 'fileUri': dirUri }
        };
        hilog.info(0x0057, 'winc.p1', 'dispatchOpen reveal dirUri=%{public}s', dirUri);
        await context.openLink(FM_OPEN_DIRECTORY_LINK, options);
      } else if (request.kind === OPEN_KIND_NEW_WINDOW) {
        // P4-A Step 3（入口预留）：新窗口 = startAbility 派生新 UIAbility 实例
        //（launchType=multiton，系统为每次启动新建窗口）；target（新窗口工作区
        // 路径）经 want parameters.workspace 传入，新实例 EntryAbility 提取后
        // 优先于最近工作区恢复。bundleName/abilityName 取自身（不硬编码）。
        const want: Want = {
          bundleName: context.abilityInfo.bundleName,
          abilityName: context.abilityInfo.name,
          parameters: { 'workspace': request.target }
        };
        hilog.info(0x0057, 'winc.p1', 'dispatchOpen new-window workspace=%{public}s', request.target);
        await context.startAbility(want);
      } else {
        hilog.warn(0x0057, 'winc.p1', 'dispatchOpen unknown kind=%{public}d', request.kind);
      }
    } catch (error) {
      const err = error as BusinessError;
      hilog.error(0x0057, 'winc.p1', 'dispatchOpen kind=%{public}d failed: %{public}d %{public}s',
        request.kind, err.code, err.message);
      this.openFailedToast(request.target);
    }
  }

  /**
   * 真实路径 → 系统文件 URI（跨应用 canonical 形式）。
   * 公共目录（/storage/…，如工作区 /storage/Users/…）：`file://docs` + 路径——
   * picker select/activateUri 同源格式（T015/T017 真机实证）；权威段 docs 是
   * 公共目录文件类 URI 的系统约定，不能省（v1 裸 file:// 空权威段接收方解析失败）。
   * 其余（应用沙箱，如 HOME=filesDir）：getUriFromPath → file://<bundleName>/…
   * （目标应用经 FLAG_AUTH_READ_URI_PERMISSION 临时授权可读）。失败兜底裸拼。
   */
  private fileUriOf(path: string): string {
    try {
      if (path.startsWith('/storage/')) {
        return `file://docs${path}`;
      }
      return fileUri.getUriFromPath(path);
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'fileUriOf failed: %{public}d %{public}s', err.code, err.message);
      return `file://${path}`;
    }
  }

  /** startAbility viewData：系统按 URI 选默认应用查看；带临时读授权（沙箱文件必需）。 */
  private async viewData(context: common.UIAbilityContext, uri: string): Promise<void> {
    const want: Want = {
      action: WANT_ACTION_VIEW_DATA,
      uri: uri,
      flags: wantConstant.Flags.FLAG_AUTH_READ_URI_PERMISSION
    };
    await context.startAbility(want);
  }

  /** 取路径的父目录（定位请求推目录用）；无父目录返回空串。 */
  private parentDirOf(path: string): string {
    const slash: number = path.lastIndexOf('/');
    return slash > 0 ? path.substring(0, slash) : '';
  }

  /** 打开失败的可见反馈（Rust 侧已按 Ok 返回，成败由本页承接）。 */
  private openFailedToast(target: string): void {
    // promptAction.showToast（模块级）API 18 起废弃 → UIContext.getPromptAction()
    try {
      this.getUIContext().getPromptAction().showToast({
        message: `无法打开：${target}`,
        duration: 2500
      });
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'openFailedToast failed: %{public}d %{public}s', err.code, err.message);
    }
  }

  // ===================== 拖放桥（P4-B 拖放批） =====================

  /**
   * 拖入物经过窗口（onDragEnter/onDragMove）转发：vp → 物理像素（乘 density）
   * 后 dragHover 进 Rust。move 逐帧高频（~8ms/120Hz），16ms 节流限 ~60Hz
   * （winc-app file_drop 落点跟踪本就 60Hz 轮询，更高频只增开销）；enter
   * 不节流立即转发（第一时间开启落点跟踪）。Rust 侧合成 CursorMoved（持续
   * 刷新 pointer.mouse——拖拽期间系统停发真实鼠标事件，ohos drop_point()
   * 回退数据源）+ HoveredFile（60Hz 落点跟踪，重复注入幂等）。
   */
  private forwardDragHover(event: DragEvent, isEnter: boolean): void {
    const now: number = Date.now();
    if (!isEnter && now - this.dragHoverLastMs < 16) {
      return;
    }
    this.dragHoverLastMs = now;
    const x: number = event.getWindowX() * this.displayDensity;
    const y: number = event.getWindowY() * this.displayDensity;
    dragHover(this.nativeSlot, x, y);
    if (isEnter) {
      hilog.info(0x0057, 'winc.p1', 'drag enter -> hover x=%{public}d y=%{public}d',
        Math.round(x), Math.round(y));
    }
  }

  /**
   * 拖入物离开窗口/拖拽取消（onDragLeave；接收方无 onDragEnd）转发：
   * dragLeave 进 Rust → HoveredFileCancelled，落点高亮消失。
   */
  private forwardDragLeave(): void {
    dragLeave(this.nativeSlot);
    hilog.info(0x0057, 'winc.p1', 'drag leave -> cancel hover');
  }

  /**
   * onDrop 转发：UDMF 解析（getData → getRecords → as File 读 uri →
   * fileUri.FileUri(uri).path 反解）→ dragDrop(paths, x, y) 进 Rust。
   * Round1-3 真机实证的解析细节：
   * - getData() 可能返回 undefined（偶发，TypeError 而非 BusinessError）——判空降级；
   * - 跨界 instanceof 不可靠（Folder extends File 却非 File 实例）——统一 as
   *   转换，非 File 记录 uri 读得 undefined，判空跳过；
   * - 多选 = 多记录逐条反解。
   * 解析出路径才回 DRAG_SUCCESSFUL（源侧正常收尾）；无路径/异常不回（源侧按
   * 默认收尾），不崩溃。
   */
  private forwardDragDrop(event: DragEvent): void {
    try {
      const data: unifiedDataChannel.UnifiedData = event.getData();
      if (data === undefined || data === null) {
        hilog.warn(0x0057, 'winc.p1', 'drag drop getData undefined, skip forward');
        return;
      }
      const records: Array<unifiedDataChannel.UnifiedRecord> = data.getRecords();
      const paths: string[] = [];
      for (let i = 0; i < records.length; i++) {
        const recordType: string = records[i].getType();
        const fileRecord: unifiedDataChannel.File = records[i] as unifiedDataChannel.File;
        const uri: string = fileRecord.uri;
        if (uri !== undefined && uri !== null && uri.length > 0) {
          paths.push(new fileUri.FileUri(uri).path);
        } else {
          hilog.info(0x0057, 'winc.p1', 'drag drop record[%{public}d] no-uri type=%{public}s',
            i, recordType);
        }
      }
      const x: number = event.getWindowX() * this.displayDensity;
      const y: number = event.getWindowY() * this.displayDensity;
      if (paths.length > 0) {
        dragDrop(this.nativeSlot, paths, x, y);
        event.setResult(DragResult.DRAG_SUCCESSFUL);
      }
      hilog.info(0x0057, 'winc.p1', 'drag drop -> forward paths=%{public}d x=%{public}d y=%{public}d',
        paths.length, Math.round(x), Math.round(y));
    } catch (error) {
      const err = error as BusinessError;
      hilog.warn(0x0057, 'winc.p1', 'drag drop forward failed: %{public}d %{public}s',
        err.code, err.message);
    }
  }

  build() {
    Stack() {
      // P4-A Step 3：槽位 <0（claimSlot 表满/LocalStorage 未注入）→ 上限提示，
      // 不建 XComponent（无 native 注册；id 模板串也无从生成）
      if (this.nativeSlot < 0) {
        Column({ space: 8 }) {
          Text('窗口数量已达上限')
            .fontSize(16)
            .fontColor('#e0e0e0')
          Text('最多同时打开 8 个窗口，请关闭部分窗口后重试。')
            .fontSize(12)
            .fontColor('#9e9e9e')
        }
        .alignItems(HorizontalAlign.Center)
        .padding({ left: 24, right: 24, top: 20, bottom: 20 })
        .borderRadius(10)
        .backgroundColor('rgba(24,24,24,0.94)')
        .border({ width: 1, color: 'rgba(158,158,158,0.4)' })
      } else {
        // 全屏渲染面：layoutWeight 占满（P0 踩坑：禁 flexGrow）。
        // P4-A Step 3：constructor id 携带本实例槽号（`winc_surface_<N>`）——
        // xcomp.cpp 注册时按 id 解析绑定该槽（component 路由，与 claimSlot
        // 同号；焦点 id 'winc_surface_node' 不变）
        XComponent({ id: `winc_surface_${this.nativeSlot}`, type: XComponentType.SURFACE, libraryname: 'entry' })
          .layoutWeight(1)
          .width('100%')
          .height('100%')
          .focusable(true)
          // 键盘事件只派发给持有 ArkUI 焦点的节点（OH_NativeXComponent key 回调），页面加载
          // 时默认给出焦点；Picker/后台切回等丢焦后由 onPageShow 重新请求
          .defaultFocus(true)
          .id('winc_surface_node')
          // 滚轮/触摸板双指轴事件（API 17+）：XComponent 原生 RegisterUIInputEventCallback
          // 的轴回调在真机上从未触发（ArkUI 轴事件 hit-test TTHRTI 为空，无响应节点），
          // ArkTS 侧挂 onAxisEvent 让节点进入轴响应命中链；是否因此打通原生回调待真机验证
          .onAxisEvent((event: AxisEvent): void => {
            hilog.info(0x0057, 'winc.p1', 'arkts axis action=%{public}d vertical=%{public}f step=%{public}d',
              event.action, event.getVerticalAxisValue(), event.scrollStep ?? -1);
          })
          // P4-B 拖放桥：ArkTS 通用拖放事件（native 路线 106103 不可行，见方法注释）。
          // 真机实证 XComponent 层独占命中拖放 hit-test（外层 Stack 同挂 0 次，已移除）
          .onDragEnter((event: DragEvent): void => {
            this.forwardDragHover(event, true);
          })
          .onDragMove((event: DragEvent): void => {
            this.forwardDragHover(event, false);
          })
          .onDragLeave((event: DragEvent): void => {
            this.forwardDragLeave();
          })
          .onDrop((event: DragEvent): void => {
            this.forwardDragDrop(event);
          })
      }

      if (ENABLE_DEBUG_PANEL) {
        Column({ space: 6 }) {
          Text(`C ABI 版本: ${this.abiVersion}`)
            .fontSize(12)
            .fontColor(Color.White)
          Text(`winc-app 线程: ${this.appRunningState ? '运行中' : '未运行'}`)
            .fontSize(12)
            .fontColor(Color.White)
          Text(`IME 允许: ${this.imeAllowedState ? '是' : '否'}`)
            .fontSize(12)
            .fontColor(Color.White)
          Button('刷新状态')
            .onClick(() => {
              this.refreshStatus();
            })
        }
        .position({ x: 12, y: 12 })
        .padding(10)
        .borderRadius(8)
        .backgroundColor('rgba(0,0,0,0.6)')
      }

      // T017：授权失效降级提示（撤销授权场景）——明确提示 + 引导重新授权；点击关闭
      if (this.authLostNotice) {
        Column({ space: 4 }) {
          Text('工作区授权已失效')
            .fontSize(15)
            .fontColor('#ffd54f')
          Text('上次的目录可能已在系统中撤销授权，本次未恢复。请通过 打开文件夹 重新选择并授权。')
            .fontSize(12)
            .fontColor('#e0e0e0')
        }
        .alignItems(HorizontalAlign.Center)
        .padding({ left: 20, right: 20, top: 12, bottom: 12 })
        .borderRadius(10)
        .backgroundColor('rgba(24,24,24,0.94)')
        .border({ width: 1, color: 'rgba(255,213,79,0.5)' })
        .position({ x: '22%', y: 56 })
        .onClick(() => {
          this.authLostNotice = false;
        })
      }
    }
    .width('100%')
    .height('100%')
  }
}
