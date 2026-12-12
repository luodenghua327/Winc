// UIAbilityContext 按 native 槽位共享（P3 系统集成批引入；P4-A Step 3 键控化）。
// 页面侧 UIContext.getHostContext() 只暴露基类 Context，而 ArkTS 严格模式
// 禁用 as 断言无法收窄；EntryAbility 在 onWindowStageCreate 时把 this.context
// 按本实例槽位（claimSlot 预占的槽号）注入，Index.ets 的系统打开桥按
// this.nativeSlot 取强类型上下文。
// multiton 下多实例并存：静态单值会被后实例覆盖（先实例的 dispatchOpen 拿到
// 后实例上下文——路由错乱），改 Map<slot, context> 键控；onDestroy 注销。
import { common } from '@kit.AbilityKit';

export class AbilityContextStore {
  private static contexts: Map<number, common.UIAbilityContext> = new Map();

  static set(slot: number, context: common.UIAbilityContext): void {
    AbilityContextStore.contexts.set(slot, context);
  }

  static get(slot: number): common.UIAbilityContext | null {
    const context: common.UIAbilityContext | undefined = AbilityContextStore.contexts.get(slot);
    return context !== undefined ? context : null;
  }

  static remove(slot: number): void {
    AbilityContextStore.contexts.delete(slot);
  }
}
