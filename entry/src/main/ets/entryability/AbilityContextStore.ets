// P3 系统集成批：UIAbilityContext 静态共享（openLink/startAbility 需要）。
// 页面侧 UIContext.getHostContext() 只暴露基类 Context，而 ArkTS 严格模式
// 禁用 as 断言无法收窄；EntryAbility 在 onWindowStageCreate 时把 this.context
// 注入本单例，Index.ets 的系统打开桥从这里取强类型上下文。
// 生命周期与进程一致，无需清理。
import { common } from '@kit.AbilityKit';

export class AbilityContextStore {
  private static abilityContext: common.UIAbilityContext | null = null;

  static set(context: common.UIAbilityContext): void {
    AbilityContextStore.abilityContext = context;
  }

  static get(): common.UIAbilityContext | null {
    return AbilityContextStore.abilityContext;
  }
}
