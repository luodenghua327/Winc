// EntryAbility — multiton 壳（P4-A Step 3）：每 OS 窗口一个 UIAbility 实例，
// 每实例一套 native 槽位（xcomp.cpp 槽表）+ winc-app 线程。
// 槽位契约（claim → bind → release）：
//   1. onCreate claimSlot() 预占 native 槽号（xcomp.cpp claimed 标记；表满 -1，
//      页面渲染上限提示并跳过 native init）；
//   2. 槽号经 LocalStorage（loadContent(path, storage)）传给页面——探针批实证
//      静态 Store 会被 multiton 后实例覆盖，槽位必须随实例传递；
//   3. 页面 XComponent id 携带同槽号（`winc_surface_<N>`），xcomp.cpp 注册时
//      按 id 绑定该槽（component 指针路由）；
//   4. onDestroy stopApp(slot)（注入 CloseRequested，winc-app 线程自然退出——
//      槽复用前提）→ releaseSlot(slot)（槽表归还：claimed/component/surface
//      状态）→ 上下文注销。
// 新窗口（kind=3，入口预留）：startAbility 经 want parameters.workspace 传入
// 新窗口工作区路径，onCreate 提取后随 LocalStorage 传给页面，优先于最近工作区
// 恢复（同进程会话授权已激活，直接 setStartupFolder 复用）。
import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';
import { claimSlot, stopApp, releaseSlot } from 'libentry.so';
import { AbilityContextStore } from './AbilityContextStore';

const DOMAIN = 0x0000;

// LocalStorage 初始化字面量的显式类型（arkts-no-untyped-obj-literals）：
// 键 'slot'/'workspace' 与 Index.ets 侧 get<number>('slot')/get<string>('workspace') 对应
interface SlotStorageInit {
  slot: number;
  workspace: string;
}

export default class EntryAbility extends UIAbility {
  // 本实例的 native 槽位（onCreate claimSlot 预占；-1 = 表满/未预占）
  private slot: number = -1;
  // 新窗口工作区（want parameters.workspace，kind=3 入口预留；空串 = 常规启动）
  private workspace: string = '';

  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    // 槽位预占须先于 loadContent（页面 XComponent id 依赖槽号）
    this.slot = claimSlot();
    // 新窗口请求的工作区路径（want.parameters 值类型不定，typeof 窄化取 string；
    // 键 'workspace' 与下方 LocalStorage 字面量键一致）
    const params: Record<string, Object> | undefined = want.parameters;
    if (params !== undefined) {
      const value: Object | undefined = params['workspace'];
      if (typeof value === 'string') {
        this.workspace = value;
      }
    }
    hilog.info(DOMAIN, 'testTag', '%{public}s',
      `Ability onCreate slot=${this.slot} workspace=${this.workspace ? 'yes' : 'no'}`);
  }

  onDestroy(): void {
    hilog.info(DOMAIN, 'testTag', `Ability onDestroy slot=${this.slot}`);
    if (this.slot < 0) {
      return; // 未预占槽（表满实例）：无 native 资源可清理
    }
    // 顺序：stopApp（注入 CloseRequested → winc-app 线程关闭全部窗口后事件循环
    // 自然退出，槽复用前提）→ releaseSlot（xcomp 槽表归还，迟发 present 的
    // null-window 早退安全）→ 上下文注销
    const running: number = stopApp(this.slot);
    const releaseStatus: number = releaseSlot(this.slot);
    AbilityContextStore.remove(this.slot);
    hilog.info(DOMAIN, 'testTag',
      `Ability onDestroy cleanup slot=${this.slot} stillRunning=${running} release=${releaseStatus}`);
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    // Main window is created, set main page for this ability
    hilog.info(DOMAIN, 'testTag', `Ability onWindowStageCreate slot=${this.slot}`);

    // P3 系统集成批：注入 UIAbilityContext（Index.ets 系统打开桥的
    // openLink/startAbility 需要；getHostContext 只暴露基类 Context）。
    // P4-A Step 3：multiton 下多实例并存，按槽位键控（后实例不再覆盖先实例）
    AbilityContextStore.set(this.slot, this.context);

    // P4-A Step 3：槽位/新窗口工作区经 LocalStorage 传给页面（静态成员会被
    // multiton 后实例覆盖；页面侧 getUIContext().getSharedLocalStorage() 读取）。
    // 初始化字面量须有显式类型（arkts-no-untyped-obj-literals），声明
    // SlotStorageInit 承载；LocalStorage 构造按 Object.keys 取键值
    const storageInit: SlotStorageInit = { slot: this.slot, workspace: this.workspace };
    const storage: LocalStorage = new LocalStorage(storageInit);
    windowStage.loadContent('pages/Index', storage, (err) => {
      if (err.code) {
        hilog.error(DOMAIN, 'testTag', 'Failed to load the content. Cause: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, 'testTag', 'Succeeded in loading the content.');
    });

    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
    } catch (err) {
      hilog.error(DOMAIN, 'testTag', 'Failed to set colorMode. Cause: %{public}s', JSON.stringify(err));
    }
  }

  onWindowStageDestroy(): void {
    // Main window is destroyed, release UI related resources
    hilog.info(DOMAIN, 'testTag', `Ability onWindowStageDestroy slot=${this.slot}`);
  }

  onForeground(): void {
    // Ability has brought to foreground
    hilog.info(DOMAIN, 'testTag', `Ability onForeground slot=${this.slot}`);
  }

  onBackground(): void {
    // Ability has back to background
    hilog.info(DOMAIN, 'testTag', `Ability onBackground slot=${this.slot}`);
  }
}
