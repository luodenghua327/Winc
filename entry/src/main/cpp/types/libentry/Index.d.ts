/**
 * libentry.so 导出声明（ABI v11，P4-A multiton）。
 * 槽位契约（Step 3 起）：EntryAbility onCreate claimSlot() 预占槽号 →
 * LocalStorage 传给页面 → XComponent id `winc_surface_<N>` 注册绑定 →
 * onDestroy releaseSlot(slot) 归还。实例级导出全部带 `slot` 首参（0..7）。
 * fsProbe/activateUri 为进程级诊断，不带 slot。
 */

export interface WincStatusInfo {
  version: number;
  running: boolean;
  imeAllowed: boolean;
}

/** 待处理的系统面板请求（takePickRequest 轮询取得；panel：0=选文件 1=选目录 2=保存） */
export interface WincPickRequest {
  panel: number;
  name: string;
}

/**
 * 待处理的系统打开请求（takeOpenRequest 轮询取得，P3 系统集成批；
 * kind：0=链接（openLink） 1=文件（viewData 默认应用） 2=定位（文件管理器中显示，
 * target 为原文件路径，父目录由 ArkTS 推导）；null = 无待处理请求）。
 * 取出即消费（fire-and-forget，无回投）。
 */
export interface WincOpenRequest {
  kind: number;
  target: string;
}

/**
 * 启动真实 winc-app（P4-A v11：slot 首参）。
 * @param slot 实例槽位（Step 1 恒 0）
 * @param density display.densityPixels（鼠标 vp 坐标换物理像素）
 * @param filesDir context.filesDir（作为 HOME，配置/状态落应用沙箱）
 * @returns 0 = 已启动/运行中；1 = winc-app 线程已结束；2 = 派生失败；
 *          3 = 槽位暂不支持（Step 1 仅 slot 0）；100+ = 参数错误
 */
export const startApp: (slot: number, density: number, filesDir: string) => number;

/** 请求关闭（注入 CloseRequested，winc-app 关闭全部窗口后事件循环自然退出）；返回当前是否仍在运行 */
export const stopApp: (slot: number) => number;

/** winc-app 线程判活（诊断/看门） */
export const appRunning: (slot: number) => boolean;

export const getVersion: () => WincStatusInfo;

/**
 * 设置最近授权工作区（T016，dataPreferences 读出；须在 startApp 之前调用，
 * winc-app 无原生现场时兜底打开该目录）。空串 = 无。
 */
export const setStartupFolder: (slot: number, path: string) => number;

/**
 * 轮询待处理的系统面板请求（~300ms；同一请求只上报一次；null = 无待处理请求）。
 * 取得请求后必须以 pickResult/pickFailed 之一回投（含用户取消），请求不可悬空。
 */
export const takePickRequest: (slot: number) => WincPickRequest | null;

/**
 * 回投选择结果：path = fileUri.FileUri(uri).path 转出的真实路径；null/空串 = 用户取消。
 */
export const pickResult: (slot: number, path: string | null) => number;

/** 回投失败与原因（Picker 异常/无法弹出的降级路径） */
export const pickFailed: (slot: number, message: string) => number;

/**
 * 轮询待处理的系统打开请求（~300ms，一次一条取出即消费；P3 系统集成批）。
 * winc 侧 system.rs 四个打开入口的 ohos 分支入队（替代 xdg-open），
 * 真实成败由 ArkTS 侧承接（hilog + toast），无回投。
 */
export const takeOpenRequest: (slot: number) => WincOpenRequest | null;

/**
 * 诊断（T017）：应用进程内 stat + read_dir `path`。
 * @returns 目录条目数（不含 . / ..）；stat 失败 -1；opendir 失败 -2
 */
export const fsProbe: (path: string) => number;

/**
 * 激活已持久化授权的 URI（T016/T017，native OH_FileShare_ActivatePermission，同步）。
 * 鸿蒙 PC 持久化授权只入库不生效，新进程须激活，否则工作区 readdir EPERM 空树。
 * @returns 0 = 激活成功；其余为 FileShare 错误码
 */
export const activateUri: (uri: string) => number;

/**
 * winc-app 当前是否允许 IME 输入（takes_text 门控；T024 IME 桥 ~250ms 轮询：
 * true 且未挂载 → attach，false 且已挂载 → detach）。
 */
export const imeAllowed: (slot: number) => boolean;

/**
 * 一次性取走 winc-app 经 set_ime_cursor_area 上报的光标区（窗口相对物理像素
 * [x, y, w, h]；null = 无新上报，winc 侧按区域变化去重）。
 * ArkTS 叠加窗口偏移（windowProperties.rect）换算 CursorInfo
 * （屏幕绝对物理像素）后 updateCursor 锚定候选窗。
 */
export const takeImeCursorArea: (slot: number) => number[] | null;

/**
 * 框架通道 on('insertText') 提交文本 → Ime::Commit 喂 winc-app 既有插入路径。
 * @returns 1 = 已注入
 */
export const imeCommit: (slot: number, text: string) => number;

/**
 * 框架通道 on('deleteLeft') 退格 count 字符 → 合成 BACKSPACE 键对，
 * 走 winc-app 既有退格键路径。
 */
export const imeDeleteLeft: (slot: number, count: number) => number;

/**
 * 框架通道 on('sendFunctionKey') 回车（T027）→ 合成 ENTER 键对，
 * 走 winc-app 既有回车键路径（palette 执行 / 搜索对话框运行 / 编辑器换行）。
 */
export const imeEnter: (slot: number) => number;

/**
 * 拖放桥（P4-B）：拖入物经过窗口（onDragEnter/onDragMove）转发。坐标为物理
 * 像素窗口相对坐标（vp 已乘 density）。Rust 侧合成 CursorMoved（持续刷新
 * pointer.mouse，ohos drop_point() 回退数据源）+ HoveredFile（开启 60Hz 落点跟踪）。
 */
export const dragHover: (slot: number, x: number, y: number) => number;

/**
 * 拖放桥（P4-B）：拖入物离开窗口/拖拽取消（onDragLeave；接收方无 onDragEnd）
 * → HoveredFileCancelled，落点高亮消失。
 */
export const dragLeave: (slot: number) => number;

/**
 * 拖放桥（P4-B）：拖入物松手（onDrop）转发。paths 为 UDMF 记录反解出的真实
 * 路径（fileUri.FileUri(uri).path）。Rust 侧先合成 CursorMoved（松手坐标先进
 * pointer.mouse，逐 path 的 DroppedFile 落点精确）再逐 path 发 DroppedFile
 * （上游多文件多次发语义）。
 */
export const dragDrop: (slot: number, paths: Array<string>, x: number, y: number) => number;

/**
 * 显式释放 native 实例槽（P4-A multiton；onDestroy 调用）。
 * 清槽位路由键、claimed 预占标记与该槽 surface/输入状态；重复释放幂等。
 * @returns 0 = 已释放/本就空闲；1 = slot 越界
 */
export const releaseSlot: (slot: number) => number;

/**
 * 预占 native 实例槽（P4-A Step 3；EntryAbility onCreate 调用，先于页面加载，
 * 槽号经 LocalStorage 传给页面，XComponent id `winc_surface_<N>` 携带同槽号）。
 * @returns 槽位号 0..7；-1 = 表满（页面渲染上限提示并跳过 native init）
 */
export const claimSlot: () => number;
