// M4：XComponent(SURFACE) + 测试面板（渲染开关 / 统计轮询 / 事件计数）。
// M5：文件授权实测区（DocumentViewPicker + persistPermission → Rust fsProbe）。
// M8：进程限制实测（随包 ELF exec）+ walk 规模复测。
import { WincVersionInfo, getVersion, startRender, stopRender, resetStats, fsProbe,
  execProbe, walkScaleProbe } from 'libentry.so';
import { picker, fileShare, fileUri, fileIo } from '@kit.CoreFileKit';
import { BusinessError } from '@kit.BasicServicesKit';

// Rust fsProbe 返回的 JSON 报告（契约见 cpp/winc-ohos/src/lib.rs）
interface FsStepInfo {
  k: string;
  ok: boolean;
  d: string;
}

interface FsReportInfo {
  path: string;
  all_ok: boolean;
  steps: FsStepInfo[];
}

// M8 报告（exec/walkScale 共用结构，path 字段名不同故不纳入）
interface M8ReportInfo {
  all_ok: boolean;
  steps: FsStepInfo[];
}

@Entry
@Component
struct Index {
  @State abiVersion: string = '-';
  @State rendering: boolean = false;
  @State frames: number = 0;
  @State touches: number = 0;
  @State mice: number = 0;
  // M5 文件授权状态
  @State fsDirUri: string = '';
  @State fsDirPath: string = '';
  @State fsBusy: boolean = false;
  @State fsResultLines: string[] = [];
  private timerId: number = -1;
  // M8 状态
  @State m8Busy: boolean = false;
  @State m8ResultLines: string[] = [];

  aboutToAppear(): void {
    this.poll();
    this.timerId = setInterval(() => {
      this.poll();
    }, 500);
  }

  aboutToDisappear(): void {
    if (this.timerId !== -1) {
      clearInterval(this.timerId);
      this.timerId = -1;
    }
  }

  private poll(): void {
    const info: WincVersionInfo = getVersion();
    this.abiVersion = `${info.version}`;
    this.rendering = info.rendering;
    this.frames = info.frames;
    this.touches = info.touches;
    this.mice = info.mice;
  }

  // M5：选择文件夹 → 临时授权 → 持久化授权 → 取真实路径
  private async pickFolder(): Promise<void> {
    if (this.fsBusy) {
      return;
    }
    this.fsBusy = true;
    try {
      const options = new picker.DocumentSelectOptions();
      options.maxSelectNumber = 1;
      options.selectMode = picker.DocumentSelectMode.FOLDER;
      const documentPicker = new picker.DocumentViewPicker(getContext(this));
      const uris: string[] = await documentPicker.select(options);
      if (uris.length === 0) {
        this.fsBusy = false;
        return;
      }
      const uri = uris[0];
      // 持久化读写授权（需 ohos.permission.FILE_ACCESS_PERSIST）
      const policyInfo: fileShare.PolicyInfo = {
        uri: uri,
        operationMode: fileShare.OperationMode.READ_MODE | fileShare.OperationMode.WRITE_MODE
      };
      const policies: fileShare.PolicyInfo[] = [policyInfo];
      fileShare.persistPermission(policies).then(() => {
        this.fsDirUri = uri;
        // file:// URI → 真实路径（std::fs 可直接访问的目标）
        const fu = new fileUri.FileUri(uri);
        this.fsDirPath = fu.path;
        this.fsResultLines = ['已授权: ' + this.fsDirPath];
        this.fsBusy = false;
      }).catch((err: BusinessError<Array<fileShare.PolicyErrorResult>>) => {
        this.fsResultLines = [`persistPermission 失败 code=${err.code} msg=${err.message}`];
        // 即使持久化失败，Picker 临时授权仍然有效，继续记录路径供实测
        const fu = new fileUri.FileUri(uri);
        this.fsDirPath = fu.path;
        this.fsBusy = false;
      });
    } catch (error) {
      const err = error as BusinessError;
      this.fsResultLines = [`选择文件夹失败 code=${err.code} msg=${err.message}`];
      this.fsBusy = false;
    }
  }

  // M5：对授权目录执行 Rust fsProbe（stat/遍历/读写/mmap/inotify）
  private runFsProbe(): void {
    if (this.fsBusy || this.fsDirPath === '') {
      if (this.fsDirPath === '') {
        this.fsResultLines = ['请先选择并授权一个文件夹'];
      }
      return;
    }
    this.fsBusy = true;
    this.fsResultLines = ['实测中...'];
    try {
      const reportJson: string = fsProbe(this.fsDirPath);
      const report = JSON.parse(reportJson) as FsReportInfo;
      const lines: string[] = [];
      lines.push(report.all_ok ? '结果: 全部通过 ✓' : '结果: 存在失败项 ✗');
      for (const step of report.steps) {
        lines.push(`${step.ok ? '✓' : '✗'} ${step.k}: ${step.d}`);
      }
      this.fsResultLines = lines;
    } catch (error) {
      const err = error as BusinessError;
      this.fsResultLines = [`fsProbe 异常 code=${err.code} msg=${err.message}`];
    }
    this.fsBusy = false;
  }

  // M8-1：rawfile 里的静态 hello_elf 拷到 cacheDir → Rust chmod 0700 + execve
  private async runExecProbe(): Promise<void> {
    if (this.m8Busy) {
      return;
    }
    this.m8Busy = true;
    this.m8ResultLines = ['拷贝 ELF 中...'];
    try {
      const context = getContext(this);
      const data: Uint8Array = await context.resourceManager.getRawFileContent('hello_elf');
      const target: string = `${context.cacheDir}/hello_elf`;
      const file = fileIo.openSync(target, fileIo.OpenMode.READ_WRITE | fileIo.OpenMode.CREATE | fileIo.OpenMode.TRUNC);
      fileIo.writeSync(file.fd, data.buffer as ArrayBuffer);
      fileIo.closeSync(file);
      this.m8ResultLines = ['exec 中...'];
      const reportJson: string = execProbe(target);
      const report = JSON.parse(reportJson) as M8ReportInfo;
      const lines: string[] = [];
      lines.push(report.all_ok ? '结果: ELF exec 成功（P2 工具链空间大）✓' : '结果: ELF exec 被拒（预期内）✗');
      for (const step of report.steps) {
        lines.push(`${step.ok ? '✓' : '✗'} ${step.k}: ${step.d}`);
      }
      this.m8ResultLines = lines;
    } catch (error) {
      const err = error as BusinessError;
      this.m8ResultLines = [`execProbe 异常 code=${err.code} msg=${err.message}`];
    }
    this.m8Busy = false;
  }

  // M8-2：应用私有目录合成 520 文件树复测 walk cap 逻辑（无需授权）
  private runWalkScale(): void {
    if (this.m8Busy) {
      return;
    }
    this.m8Busy = true;
    this.m8ResultLines = ['复测中...'];
    try {
      const context = getContext(this);
      const reportJson: string = walkScaleProbe(context.cacheDir);
      const report = JSON.parse(reportJson) as M8ReportInfo;
      const lines: string[] = [];
      lines.push(report.all_ok ? '结果: walk 规模复测通过 ✓' : '结果: 存在失败项 ✗');
      for (const step of report.steps) {
        lines.push(`${step.ok ? '✓' : '✗'} ${step.k}: ${step.d}`);
      }
      this.m8ResultLines = lines;
    } catch (error) {
      const err = error as BusinessError;
      this.m8ResultLines = [`walkScaleProbe 异常 code=${err.code} msg=${err.message}`];
    }
    this.m8Busy = false;
  }

  build() {
    Column() {
      Row({ space: 12 }) {
      XComponent({ id: 'winc_surface', type: XComponentType.SURFACE, libraryname: 'entry' })
        .layoutWeight(1)
        .height('100%')

      Scroll() {
        Column({ space: 10 }) {
          Text('Winc P0 Spike')
            .fontSize(20)
            .fontWeight(FontWeight.Bold)

          Text(`C ABI 版本: ${this.abiVersion}`)
          Text(`渲染线程: ${this.rendering ? '运行中' : '已暂停'}`)
          Text(`帧计数: ${this.frames}`)
          Text(`触摸事件: ${this.touches}`)
          Text(`鼠标事件: ${this.mice}`)

          Button('开始渲染')
            .width('100%')
            .onClick(() => {
              startRender();
              this.poll();
            })
          Button('暂停渲染')
            .width('100%')
            .onClick(() => {
              stopRender();
              this.poll();
            })
          Button('重置统计')
            .width('100%')
            .backgroundColor(Color.Gray)
            .onClick(() => {
              resetStats();
              this.poll();
            })

          Divider().margin({ top: 4, bottom: 4 })
          Text('文件授权实测 (M5)')
            .fontSize(16)
            .fontWeight(FontWeight.Bold)

          Button(this.fsBusy ? '处理中...' : '选择文件夹')
            .width('100%')
            .backgroundColor(Color.Green)
            .onClick(() => {
              this.pickFolder();
            })
          Button('FS 实测 (读写/遍历/mmap/inotify)')
            .width('100%')
            .onClick(() => {
              this.runFsProbe();
            })

          if (this.fsDirPath !== '') {
            Text(`目录: ${this.fsDirPath}`)
              .fontSize(12)
              .fontColor(Color.Gray)
          }
          ForEach(this.fsResultLines, (line: string) => {
            Text(line)
              .fontSize(12)
              .fontColor(line.startsWith('✓') || line.startsWith('结果: 全部通过') ? Color.Green :
                (line.startsWith('✗') || line.includes('失败') || line.includes('异常') ? Color.Red : Color.Black))
          }, (line: string) => line)

          Divider().margin({ top: 4, bottom: 4 })
          Text('进程限制实测 (M8)')
            .fontSize(16)
            .fontWeight(FontWeight.Bold)

          Button(this.m8Busy ? '处理中...' : 'ELF exec 实测（随包静态 ELF）')
            .width('100%')
            .backgroundColor(Color.Orange)
            .onClick(() => {
              this.runExecProbe();
            })
          Button('walk 规模复测（合成 520 文件树）')
            .width('100%')
            .onClick(() => {
              this.runWalkScale();
            })
          ForEach(this.m8ResultLines, (line: string) => {
            Text(line)
              .fontSize(12)
              .fontColor(line.startsWith('✓') || line.includes('成功') ? Color.Green :
                (line.startsWith('✗') || line.includes('被拒') || line.includes('异常') ? Color.Red : Color.Black))
          }, (line: string) => line)

          Text('渲染控制只暂停画面更新，surface 生命周期仍由系统管理。')
            .fontSize(12)
            .fontColor(Color.Gray)
        }
        .width('100%')
        .alignItems(HorizontalAlign.Start)
      }
      .width(300)
      .height('100%')
      .scrollBar(BarState.Auto)
      .backgroundColor('#F5F5F5')
      }
      .width('100%')
      .layoutWeight(1)
    }
    .width('100%')
    .height('100%')
    .backgroundColor(Color.White)
  }
}
