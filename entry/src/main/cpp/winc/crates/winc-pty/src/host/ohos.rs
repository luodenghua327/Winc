//! OHOS 的进程内终端后端。
//!
//! ohos 沙箱禁止 execve 包内的可执行文件（SELinux W^X，已实测，勿重试），辅助进程方案不可行；
//! 系统的 mksh 可以直接 fork+exec（探针证据 `docs/p2_term_mksh_probe.txt`）。这里在应用进程内的
//! 一个线程里跑完整的事件循环（本文件），shell 是 `/system/bin/sh -i` 的子进程，输入输出走管道。
//!
//! 没有伪终端：提示符、告警走标准错误，标准输出和标准错误接同一根管道合流（内核级合并保证顺序）；
//! shell 收不到回显，行编辑（攒行、退格、Ctrl+C）由 [`LineEdit`] 在本地做。已知限制：
//!
//! - 行缓冲提交模型：`read -n1`、原始读的应用受损；已提交的行无法收回。
//! - 运行中 shell 的 `COLUMNS`/`LINES` 是启动时注入的静态值，改尺寸不更新（无 TIOCSWINSZ）。
//! - 退出检测没有 SIGCHLD 自管道：靠输出管道挂断加 [`EXIT_POLL`] 轮询发现；后台作业占着管道时
//!   `Exited` 最晚延迟 [`EXIT_POLL`]。
//! - shell 集成（OSC 133）不注入，前台进程只在启动时报一次名字。
//!
//! 帧调度、待写输入、事件合并等逻辑与 `src/helper.rs`（辅助进程的事件循环，ohos 上不参与构建）
//! 保持一致；上游对 helper.rs 的改动需要人工同步到本文件。

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::protocol::{
    Decoder, Event, FromHelper, Line, MAGIC, Message, Size, StartFailure, Theme, ToHelper, VERSION,
};
use crate::term::width::char_width;
use crate::term::Terminal;

/// 单次读取子进程输出的缓冲大小（字节），取 [`READ_BUDGET`] 的十六分之一。
const READ_CHUNK: usize = 64 << 10;
/// 每轮循环里一个终端最多读的字节数（字节）。
const READ_BUDGET: usize = 1 << 20;
/// 待写进 shell 的字节上限（字节），16 MiB。
///
/// shell 不读输入时，再来的输入（粘贴、按键、对查询的回答）一律丢弃，内存占用不会持续增长。
const MAX_PENDING_INPUT: usize = 16 << 20;
/// 一条历史回答里行的总字节上限（字节），超过就分几条发。
const HISTORY_CHUNK: usize = 8 << 20;
/// 同步输出（模式 2026）最多等待的时长；期限一到就按已收到的内容发一帧。
const SYNC_TIMEOUT: Duration = Duration::from_millis(150);
/// 关掉终端后等子进程自己退出的时间，过了就发 SIGKILL。
const HANGUP_GRACE: Duration = Duration::from_millis(500);
/// 已经关掉的终端里子进程还没回收时，检查退出的间隔。
const JOB_POLL: Duration = Duration::from_millis(50);
/// 还活着的 shell 的退出检查间隔：没有 SIGCHLD，靠 `try_wait` 轮询发现
/// （后台作业占着输出管道时没有挂断事件）。
const EXIT_POLL: Duration = Duration::from_millis(100);
/// 主程序退出后等待子进程全部退出的最长时间（毫秒）。
const FINISH_WAIT: Duration = Duration::from_millis(2 * HANGUP_GRACE.as_millis() as u64);
/// 一次交给终端仿真的输出的大小（字节，4 KiB）：每交一段核对一次这一轮的工作量。
const FEED_PIECE: usize = 4 << 10;

/// 启动进程内终端后端：返回主程序写给后端的管道和读回答的管道。
///
/// 后端跑在名为「winc 终端」的线程里，与主程序之间用两根管道按 [`crate::protocol`] 的分帧协议
/// 通信——完整复用 [`crate::host::client`] 的收发线程和分帧逻辑（部分读、背压、关闭语义都由它
/// 处理）。
pub fn start_backend() -> io::Result<(Box<dyn Write + Send>, Box<dyn Read + Send>)> {
    // `std::io::pipe()` 返回（读端, 写端）：消息管道的写端交给主程序，读端属于本后端。
    let (messages, messages_write) = std::io::pipe()?;
    // 回答管道的写端属于本后端，读端交给主程序。
    let (replies_read, replies) = std::io::pipe()?;
    thread::Builder::new()
        .name("winc 终端".into())
        .spawn(move || {
            if let Err(error) = run(messages, replies) {
                eprintln!("winc-pty: 终端后端退出：{error}");
            }
        })?;
    Ok((Box::new(messages_write), Box::new(replies_read)))
}

/// 终端后端的事件循环：跑到主程序关掉管道（或者最后一个终端关掉）为止。
fn run(messages: PipeReader, replies: PipeWriter) -> io::Result<()> {
    let mut backend = Backend {
        tabs: BTreeMap::new(),
        closing: Vec::new(),
        decoder: Decoder::default(),
        out: Vec::new(),
        theme: None,
        spawned: false,
        buf: vec![0; READ_CHUNK],
        messages,
        replies,
    };
    backend.send(&FromHelper::Hello {
        magic: MAGIC,
        version: VERSION,
        build: winc_version::VERSION.into(),
    });
    backend.flush()?;

    let result = loop {
        match backend.turn() {
            Ok(true) => {}
            Ok(false) => break Ok(()),
            Err(error) => break Err(error),
        }
    };
    backend.finish();
    result
}

/// 一个终端标签：终端仿真、子进程和它的管道。
struct Tab {
    /// 终端仿真状态：屏幕、回滚缓冲、命令块和待发事件。
    term: Terminal,
    /// shell 退出并回收以后为 `None`。
    child: Option<Child>,
    /// shell 的标准输入；Ctrl+D 以后为 `None`（shell 读到结尾后退出）。
    stdin: Option<ChildStdin>,
    /// shell 的标准输出和标准错误合流后的读端（非阻塞）。
    output: PipeReader,
    /// 还没写进 shell 的字节，上限见 [`MAX_PENDING_INPUT`]。
    input: PendingInput,
    /// 行规程：本地攒行、回显。
    line: LineEdit,
    /// 裸换行→回车换行的转换状态（没有伪终端，见 [`Onlcr`]）。
    onlcr: Onlcr,
    /// 转换后的输出暂存，喂给终端仿真后清空复用。
    converted: Vec<u8>,
    /// 主程序给的额度：可以再发一帧。
    credit: bool,
    /// 分几次发来的输入还没收完时，是否收下余下的部分；没有进行中的输入时为 `None`。
    ///
    /// 收到第一段时就按整次输入的大小定下，整次输入一起收下或者一起丢弃。
    pasting: Option<bool>,
    /// 是否读到了结尾（shell 和它的子进程都把管道关了）。
    eof: bool,
    /// 读到了、这一轮的工作量用完时还没交给终端仿真的输出，下一轮先处理。
    unfed: Vec<u8>,
    /// 开始等待同步输出结束的时刻；不在同步中时为 `None`。
    sync_since: Option<Instant>,
    /// 收到 [`ToHelper::Stop`] 以后到期强制结束的时刻；没有时为 `None`。
    stopping: Option<Instant>,
    /// 启动时写入过 `banner`（运行配置的标签）：程序退出时写入命令结束标记。
    banner: bool,
    /// 保存最近输出的文件，见 [`ToHelper::Spawn`] 的 `record`。
    record: Option<PathBuf>,
}

/// 已经关掉、等子进程退出的终端。
struct Closing {
    /// 关掉的 shell；退出后回收。
    child: Child,
    /// 到这个时刻仍未退出就发 SIGKILL；已经发过时为 `None`。
    kill_at: Option<Instant>,
}

/// 终端后端：各终端标签、收发缓冲和管道。
struct Backend {
    /// 各终端标签，键是主程序分配的标签号（从 0 起）。
    tabs: BTreeMap<u16, Tab>,
    /// 已经关掉、等子进程退出的终端。
    closing: Vec<Closing>,
    /// 解析主程序发来的字节。
    decoder: Decoder,
    /// 待写给主程序的字节。
    out: Vec<u8>,
    /// 回答颜色查询用的主题。
    theme: Option<Theme>,
    /// 是否新建过终端；没有开过终端时管道关闭才退出。
    spawned: bool,
    /// 主程序发来的消息的读端。
    messages: PipeReader,
    /// 写给主程序的回答的写端。
    replies: PipeWriter,
    /// 读消息和子进程输出共用的缓冲，长度见 [`READ_CHUNK`]。
    buf: Vec<u8>,
}

impl Backend {
    /// 循环一轮：`poll` 等到有事可做，处理消息和输出、回收退出的子进程，再发帧。
    ///
    /// 返回 `false` 时退出。
    fn turn(&mut self) -> io::Result<bool> {
        let mut fds = vec![pollfd(self.messages.as_raw_fd(), libc::POLLIN)];
        let mut ids = Vec::new();
        for (&id, tab) in &self.tabs {
            let mut events = 0;
            if !tab.eof {
                events |= libc::POLLIN;
            }
            if tab.stdin.is_some() && !tab.input.is_empty() {
                events |= libc::POLLOUT;
            }
            if events != 0 {
                fds.push(pollfd(tab.output.as_raw_fd(), events));
                ids.push(id);
            }
        }
        poll(&mut fds, self.timeout())?;

        if fds[0].revents != 0 && !self.read_messages()? {
            return Ok(false);
        }
        for (fd, id) in fds[1..].iter().zip(ids) {
            if let Some(tab) = self.tabs.get_mut(&id) {
                let readable = fd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0;
                if readable || !tab.unfed.is_empty() {
                    read_output(tab, &mut self.buf);
                }
                if fd.revents & libc::POLLOUT != 0 {
                    write_input(tab);
                }
            }
        }
        self.reap();
        self.settle_closing();
        self.kill_overdue();
        self.send_frames();
        self.flush()?;

        Ok(!(self.spawned && self.tabs.is_empty() && self.closing.is_empty()))
    }

    /// 返回 `poll` 最多等待的毫秒数。
    ///
    /// 取同步输出、SIGKILL、等待回收各期限中最近的一个，上限 1000 加 1 毫秒（加 1 避免 0 被当作
    /// 一直等待）；没有期限时返回 -1，表示一直等待。没有 SIGCHLD，还活着的 shell 按
    /// [`EXIT_POLL`] 轮询退出（后台作业占着管道时没有挂断事件）。
    fn timeout(&self) -> i32 {
        let now = Instant::now();
        let sync = self
            .tabs
            .values()
            .filter(|tab| tab.credit)
            .filter_map(|tab| tab.sync_since.map(|at| at + SYNC_TIMEOUT));
        let kills = self.closing.iter().filter_map(|closing| closing.kill_at);
        let stops = self.tabs.values().filter_map(|tab| tab.stopping);
        let reaps = (self.tabs.values())
            .filter(|tab| tab.child.is_some())
            .map(|_| now + EXIT_POLL);
        let settles = self.closing.iter().map(|_| now + JOB_POLL);
        // 上一轮没处理完的输出：不等新的输出，马上再来一轮。
        let unfed = (self.tabs.values().any(|tab| !tab.unfed.is_empty())).then_some(now);
        match sync
            .chain(unfed)
            .chain(kills)
            .chain(stops)
            .chain(reaps)
            .chain(settles)
            .min()
        {
            Some(at) => at.saturating_duration_since(now).as_millis().min(1000) as i32 + 1,
            None => -1,
        }
    }

    /// 读主程序发来的消息并逐条处理。
    ///
    /// 管道关闭（主程序退出了）或者数据不对时返回 `false`。
    fn read_messages(&mut self) -> io::Result<bool> {
        loop {
            let n = match self.messages.read(&mut self.buf) {
                Ok(0) => return Ok(false),
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                // 管道已经不在了：按主程序退出处理。
                Err(_) => return Ok(false),
            };
            self.decoder.push(&self.buf[..n]);
            loop {
                match self.decoder.next_message::<ToHelper>() {
                    Ok(Some(message)) => self.handle(message),
                    Ok(None) => return Ok(true),
                    Err(error) => {
                        eprintln!("winc-pty: {error}");
                        return Ok(false);
                    }
                }
            }
        }
    }

    fn handle(&mut self, message: ToHelper) {
        match message {
            ToHelper::Spawn {
                tab,
                program,
                args,
                login: _,
                cwd,
                env,
                scrollback,
                size,
                integration: _,
                banner,
                replay,
                record,
            } => self.spawn(
                tab,
                program,
                args,
                &cwd,
                env,
                scrollback,
                size,
                &banner,
                &replay,
                record.map(path_of),
            ),
            ToHelper::Input { tab, bytes, rest } => {
                let Some(tab) = self.tabs.get_mut(&tab) else {
                    return;
                };
                let keep = admit(&mut tab.pasting, tab.input.len(), bytes.len(), rest);
                if !keep || tab.child.is_none() || tab.eof || tab.stdin.is_none() {
                    return;
                }
                let typed = tab.line.key(&bytes);
                tab.term.feed(&typed.echo);
                if !typed.shell.is_empty() {
                    tab.input.extend(&typed.shell);
                }
                match typed.action {
                    // Ctrl+C：结束 shell 正在运行的命令（shell 阻塞在 wait 上，不受影响）。
                    Action::Interrupt => {
                        if let Some(child) = &tab.child {
                            interrupt(child.id());
                        }
                    }
                    // Ctrl+D：关掉标准输入，shell 读到结尾后退出。
                    Action::Eof => {
                        tab.stdin = None;
                        tab.input.clear();
                    }
                    Action::None => {}
                }
                if !tab.input.is_empty() {
                    // 先直接写一次：多数时候写得进去，不必等下一轮 poll，按键早一轮到 shell。
                    write_input(tab);
                }
            }
            ToHelper::Resize { tab, size } => {
                // 没有伪终端，改不了内核里的窗口尺寸；shell 的 COLUMNS/LINES 是启动时注入的
                // 静态值，改尺寸不更新（已知限制，见模块说明）。
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.term.resize(size);
                }
            }
            ToHelper::Credit { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.credit = true;
                }
            }
            ToHelper::History {
                tab: id,
                id: request,
                start,
                end,
            } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let (start, lines) = tab.term.history(start, end);
                    for (start, lines, more) in history_chunks(start, lines) {
                        self.send(&FromHelper::History {
                            tab: id,
                            id: request,
                            start,
                            lines,
                            more,
                        });
                    }
                }
            }
            ToHelper::Clear { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    tab.term.clear();
                }
            }
            ToHelper::Record { tab, save } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    if save {
                        record(tab);
                    } else if let Some(path) = tab.record.take() {
                        remove(&path);
                    }
                }
            }
            ToHelper::Close { tab } => {
                if let Some(mut tab) = self.tabs.remove(&tab)
                    && let Some(child) = tab.child.take()
                {
                    // 挂断整个进程组，到期仍未退出时由 `kill_overdue` 强制结束。
                    kill_tree(child.id(), libc::SIGHUP);
                    self.closing.push(Closing {
                        child,
                        kill_at: Some(Instant::now() + HANGUP_GRACE),
                    });
                }
            }
            ToHelper::Stop { tab } => {
                if let Some(tab) = self.tabs.get_mut(&tab) {
                    let child = tab.child.as_ref().map(Child::id);
                    if tab.stopping.is_none() && let Some(pid) = child {
                        kill_tree(pid, libc::SIGHUP);
                        tab.stopping = Some(Instant::now() + HANGUP_GRACE);
                    }
                }
            }
            ToHelper::Theme(theme) => {
                self.theme = Some(theme);
                for tab in self.tabs.values_mut() {
                    tab.term.set_theme(Some(theme));
                }
            }
        }
    }

    /// 新建终端并登记标签：解析程序路径、合并环境、启动子进程；失败时发 `Failed`。
    #[allow(clippy::too_many_arguments)]
    fn spawn(
        &mut self,
        id: u16,
        program: Option<Vec<u8>>,
        args: Vec<Vec<u8>>,
        cwd: &[u8],
        env: Vec<(Vec<u8>, Vec<u8>)>,
        scrollback: u32,
        size: Size,
        banner: &[u8],
        replay: &[u8],
        record: Option<PathBuf>,
    ) {
        if self.tabs.contains_key(&id) {
            self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::Refused,
                program: String::new(),
                error: format!("terminal {id} already exists"),
            });
            return;
        }
        let env = environment(env, size);
        // 没给程序时用系统 mksh 交互运行；给了的按原样跑（运行配置的路径）。
        let (program, args) = match program.filter(|p| !p.is_empty()) {
            Some(program) => (program, args),
            None => (b"/system/bin/sh".to_vec(), vec![b"-i".to_vec()]),
        };
        let Some(path) = resolve(&program, &env) else {
            self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::NotFound,
                program: String::from_utf8_lossy(&program).into_owned(),
                error: String::new(),
            });
            return;
        };
        // 没给目录时从家目录开始。
        let cwd = if cwd.is_empty() {
            lookup(&env, b"HOME").unwrap_or(b"/").to_vec()
        } else {
            cwd.to_vec()
        };
        // 输出管道：标准输出和标准错误接同一根管道（内核级合流，顺序有保证——提示符走标准
        // 错误，见 docs/p2_term_mksh_probe.txt）。
        let (output, write) = match std::io::pipe() {
            Ok(pair) => pair,
            Err(error) => {
                self.send(&FromHelper::Failed {
                    tab: id,
                    reason: StartFailure::Refused,
                    program: String::from_utf8_lossy(&program).into_owned(),
                    error: error.to_string(),
                });
                return;
            }
        };
        let error_write = match write.try_clone() {
            Ok(clone) => clone,
            Err(error) => {
                self.send(&FromHelper::Failed {
                    tab: id,
                    reason: StartFailure::Refused,
                    program: String::from_utf8_lossy(&program).into_owned(),
                    error: error.to_string(),
                });
                return;
            }
        };
        let mut command = Command::new(os_string(&path));
        command.args(args.iter().map(|arg| os_string(arg)));
        command.env_clear();
        command.envs(env.iter().map(|(key, value)| (os_string(key), os_string(value))));
        command.current_dir(os_string(&cwd));
        command.stdin(Stdio::piped());
        command.stdout(Stdio::from(OwnedFd::from(write)));
        command.stderr(Stdio::from(OwnedFd::from(error_write)));
        // 子进程自成会话/进程组：结束时可以按进程组发信号；无控制终端，setsid 不会失败。
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        // TEMP（P2 终端批次取证）：spawn 的程序、目录和环境，证据采集后移除。
        eprintln!(
            "winc.p1: ohos spawn program={} cwd={} HOME={} PATH={}",
            String::from_utf8_lossy(&path),
            String::from_utf8_lossy(&cwd),
            String::from_utf8_lossy(lookup(&env, b"HOME").unwrap_or(b"")),
            String::from_utf8_lossy(lookup(&env, b"PATH").unwrap_or(b"")),
        );
        match command.spawn() {
            Ok(mut child) => {
                let stdin = child.stdin.take().expect("stdin 是管道");
                // 防阻塞：shell 不读输入时写不了（粘贴）；没有输出时读不了（轮询循环）。
                set_nonblock(stdin.as_raw_fd());
                set_nonblock(output.as_raw_fd());
                let mut term = Terminal::new(
                    usize::from(size.cols),
                    usize::from(size.rows),
                    scrollback as usize,
                );
                term.resize(size);
                term.set_theme(self.theme);
                term.feed(replay);
                term.feed(banner);
                let name = String::from_utf8_lossy(&program)
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_string();
                self.tabs.insert(
                    id,
                    Tab {
                        term,
                        child: Some(child),
                        stdin: Some(stdin),
                        output,
                        input: PendingInput::default(),
                        line: LineEdit::default(),
                        onlcr: Onlcr::default(),
                        converted: Vec::new(),
                        credit: true,
                        pasting: None,
                        eof: false,
                        unfed: Vec::new(),
                        sync_since: None,
                        stopping: None,
                        banner: !banner.is_empty(),
                        record,
                    },
                );
                self.spawned = true;
                // 无前台进程跟踪，只在启动时报一次名字（标签标题用）。
                self.send(&FromHelper::Process { tab: id, name });
            }
            Err(error) => self.send(&FromHelper::Failed {
                tab: id,
                reason: StartFailure::Refused,
                program: String::from_utf8_lossy(&program).into_owned(),
                error: error.to_string(),
            }),
        }
    }

    /// 回收退出的 shell：先把剩下的输出读完再报退出。
    ///
    /// 没有 SIGCHLD：靠输出管道挂断和 [`EXIT_POLL`] 轮询走到这里，`try_wait` 不阻塞。
    fn reap(&mut self) {
        let mut exited = Vec::new();
        let buf = &mut self.buf;
        for (&id, tab) in &mut self.tabs {
            let code = match tab.child.as_mut() {
                Some(child) => match child.try_wait() {
                    Ok(Some(status)) => exit_code(&status),
                    _ => continue,
                },
                None => continue,
            };
            // 先把剩下的输出读完再报退出。
            read_output(tab, buf);
            if tab.banner {
                tab.term.feed(format!("\x1b]133;D;{code}\x07").as_bytes());
            }
            tab.term.process_exited();
            tab.child = None;
            tab.stdin = None;
            tab.input.clear();
            exited.push((id, code));
        }
        for (tab, code) in exited {
            self.send(&FromHelper::Exited { tab, code });
        }
    }

    /// 释放已经退出的关掉的子进程（SIGKILL 强杀的也要回收，不留僵尸）。
    fn settle_closing(&mut self) {
        self.closing.retain_mut(|closing| {
            !matches!(closing.child.try_wait(), Ok(Some(_)) | Err(_))
        });
    }

    /// 向挂断后到期仍未退出的子进程发 SIGKILL，每个只发一次。
    fn kill_overdue(&mut self) {
        let now = Instant::now();
        for closing in &mut self.closing {
            if closing.kill_at.is_some_and(|at| now >= at) {
                kill_tree(closing.child.id(), libc::SIGKILL);
                closing.kill_at = None;
            }
        }
        for tab in self.tabs.values_mut() {
            if tab.stopping.is_some_and(|at| now >= at) {
                if let Some(child) = &tab.child {
                    kill_tree(child.id(), libc::SIGKILL);
                }
                tab.stopping = None;
            }
        }
    }

    /// 把事件、命令块、回答和帧发给主程序；帧受额度和同步输出限制。
    fn send_frames(&mut self) {
        let now = Instant::now();
        let mut messages = Vec::new();

        for (&id, tab) in &mut self.tabs {
            for event in coalesce(tab.term.take_events()) {
                messages.push(FromHelper::Event { tab: id, event });
            }
            // 命令块不等额度，变了就发：后台标签没有额度，它的命令结束时也要知道。
            if let Some(blocks) = tab.term.take_blocks() {
                let early = tab.term.renumbered();
                messages.push(FromHelper::Blocks {
                    tab: id,
                    blocks,
                    early,
                });
            }
            let responses = tab.term.take_responses();
            // 程序一直查询又不读回答（`yes $'\e[6n'`）时，回答和输入一样有上限。
            if !responses.is_empty()
                && tab.child.is_some()
                && tab.input.len() + responses.len() <= MAX_PENDING_INPUT
            {
                tab.input.extend(&responses);
                write_input(tab);
            }

            if tab.term.syncing() {
                let since = *tab.sync_since.get_or_insert(now);
                if now < since + SYNC_TIMEOUT {
                    continue;
                }
                // 过了期限：仍然发帧，下一段重新计时。
                tab.sync_since = Some(now);
            } else {
                tab.sync_since = None;
            }
            if !tab.credit {
                continue;
            }
            if let Some(frame) = tab.term.take_frame() {
                tab.credit = false;
                messages.push(FromHelper::Frame { tab: id, frame });
            }
        }
        for message in &messages {
            self.send(message);
        }
    }

    /// 主程序已退出或连接已断开：保存各终端最近的输出，结束所有子进程，不留下孤儿进程。
    ///
    /// 最多等待 [`FINISH_WAIT`]：SIGKILL 之后仍未退出的（如处于不可中断的睡眠）不再等待。
    fn finish(&mut self) {
        let tabs = std::mem::take(&mut self.tabs);
        tabs.values().for_each(record);
        let now = Instant::now();
        for tab in tabs.into_values() {
            if let Some(child) = tab.child {
                kill_tree(child.id(), libc::SIGHUP);
                self.closing.push(Closing {
                    child,
                    kill_at: Some(now + HANGUP_GRACE),
                });
            }
        }
        let deadline = now + FINISH_WAIT;
        loop {
            self.settle_closing();
            self.kill_overdue();
            if self.closing.is_empty() || Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(JOB_POLL);
        }
    }

    fn send(&mut self, message: &FromHelper) {
        message.encode(&mut self.out);
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.out.is_empty() {
            self.replies.write_all(&self.out)?;
            self.replies.flush()?;
            self.out.clear();
            self.out.shrink_to(crate::protocol::IDLE_BUFFER);
        }
        Ok(())
    }
}

/// 无行编辑器的行规程：管道上没有伪终端，shell 收不到退格、方向键这些行编辑按键，输入在本地
/// 攒成整行，回车后才发给 shell；可打印字符、退格、Ctrl+C 等在这里回显。
///
/// 已知降级：行缓冲提交模型使 `read -n1`、原始读应用受损；行内已交给 shell 的字符无法收回。
#[derive(Default)]
struct LineEdit {
    /// 行内已输入、还没提交的字节（UTF-8；分段输入可能在多字节字符中间断开，攒齐后一起提交）。
    pending: Vec<u8>,
    /// 上一段输入停在未完结的 ESC 序列中间：后面的字节先按序列的余下部分丢弃。
    escape: Escape,
}

/// ESC 序列的读取进度：主程序编码的方向键等序列没有行编辑器可转发，逐字节丢弃。
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Escape {
    /// 不在序列中。
    #[default]
    None,
    /// 见过 ESC。
    Esc,
    /// 见过 ESC `[`，等结尾字节（0x40–0x7E）。
    Csi,
    /// 见过 ESC `O`，等一个结尾字节。
    Ss3,
}

/// 一段输入经过行规程后的结果。
struct Typed {
    /// 要写给 shell 的字节。
    shell: Vec<u8>,
    /// 要回显的字节（交给终端仿真）。
    echo: Vec<u8>,
    /// 附带动作。
    action: Action,
}

/// 行规程处理输入时的附带动作。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    /// 没有。
    None,
    /// Ctrl+C：中断 shell 正在运行的命令。
    Interrupt,
    /// Ctrl+D（行内没有内容）：结束输入，shell 读到结尾后退出。
    Eof,
}

impl LineEdit {
    /// 处理一段输入字节（主程序已把按键编码成字节）。
    fn key(&mut self, bytes: &[u8]) -> Typed {
        let mut typed = Typed {
            shell: Vec::new(),
            echo: Vec::new(),
            action: Action::None,
        };
        for &byte in bytes {
            match self.escape {
                Escape::None => self.plain(byte, &mut typed),
                Escape::Esc => {
                    self.escape = match byte {
                        b'[' => Escape::Csi,
                        b'O' => Escape::Ss3,
                        _ => Escape::None,
                    };
                }
                Escape::Csi => {
                    if (0x40..=0x7e).contains(&byte) {
                        self.escape = Escape::None;
                    }
                }
                Escape::Ss3 => self.escape = Escape::None,
            }
        }
        typed
    }

    /// 处理序列外的一个字节。
    fn plain(&mut self, byte: u8, typed: &mut Typed) {
        match byte {
            b'\r' | b'\n' => {
                // 回车：整行提交给 shell。
                typed.shell.extend_from_slice(&self.pending);
                typed.shell.push(b'\n');
                self.pending.clear();
                typed.echo.extend(b"\r\n");
            }
            0x03 => {
                // Ctrl+C：丢弃整行，回显 ^C；由调用方结束运行中的命令。
                self.pending.clear();
                typed.echo.extend(b"^C\r\n");
                typed.action = Action::Interrupt;
            }
            0x04 => {
                // Ctrl+D：行内没有内容时结束输入（shell 读到结尾后退出）。
                if self.pending.is_empty() {
                    typed.action = Action::Eof;
                }
            }
            0x08 | 0x7f => {
                // 退格：从行内弹出一个字符，按它的显示宽度擦除。
                if let Some((_, width)) = pop_char(&mut self.pending) {
                    erase(&mut typed.echo, width);
                }
            }
            0x15 => {
                // Ctrl+U：擦除整行。
                while let Some((_, width)) = pop_char(&mut self.pending) {
                    erase(&mut typed.echo, width);
                }
            }
            0x1b => self.escape = Escape::Esc,
            // 其余控制字节：没有行编辑器，转发只会是乱码，丢弃。
            0x00..=0x1f => {}
            _ => {
                self.pending.push(byte);
                typed.echo.push(byte);
            }
        }
    }
}

/// 从行缓冲末尾弹出一个字符（UTF-8 感知），返回它和它的显示宽度（至少 1：组合字符虽然不占
/// 新格子，也要擦掉一格才能从屏幕上消失）；缓冲为空时返回 `None`。
fn pop_char(pending: &mut Vec<u8>) -> Option<(char, usize)> {
    let mut start = pending.len().checked_sub(1)?;
    while start > 0 && (pending[start] & 0xc0) == 0x80 {
        start -= 1;
    }
    let bytes = pending.split_off(start);
    let c = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.chars().next())
        .unwrap_or('\u{fffd}');
    Some((c, char_width(c).max(1)))
}

/// 在回显里擦掉 `width` 格：光标左移一格、覆盖空格、再左移一格。
fn erase(echo: &mut Vec<u8>, width: usize) {
    for _ in 0..width {
        echo.extend(b"\x08 \x08");
    }
}

/// 等待写入 shell 的字节。
///
/// shell 读取得慢时每次只能写入一部分：已写入的部分只记偏移，积累到一半以上才移动剩余的字节，
/// 因此总的移动量与字节数成正比。写完后释放多余的容量，一次大段粘贴不会一直占用内存。
#[derive(Default)]
struct PendingInput {
    buf: Vec<u8>,
    /// 已写入的字节数。
    start: usize,
}

impl PendingInput {
    fn len(&self) -> usize {
        self.buf.len() - self.start
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn bytes(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    fn extend(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// 记下又写入了 `n` 个字节。
    fn advance(&mut self, n: usize) {
        self.start += n;
        if self.is_empty() {
            self.clear();
        } else if self.start * 2 >= self.buf.len() {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    fn clear(&mut self) {
        self.buf.clear();
        self.buf.shrink_to(crate::protocol::IDLE_BUFFER);
        self.start = 0;
    }
}

/// 返回是否收下一条输入；`rest` 是同一次输入后面还剩的字节数。
///
/// 整次输入一起收下或者一起丢弃：只丢弃中间几段时粘贴的内容会出现缺口。
fn admit(pasting: &mut Option<bool>, pending: usize, len: usize, rest: u64) -> bool {
    let keep =
        pasting.unwrap_or_else(|| pending as u64 + len as u64 + rest <= MAX_PENDING_INPUT as u64);
    *pasting = (rest > 0).then_some(keep);
    keep
}

/// 一轮里按种类合并可覆盖的事件，链接和打开请求按原序全部保留。
fn coalesce(mut events: Vec<Event>) -> Vec<Event> {
    // 命令边界由后端切成块另发（`Blocks`），主程序不用。
    events.retain(|e| !matches!(e, Event::Command(_)));
    if events.len() <= 1 {
        return events;
    }
    let keep_last = |e: &Event| {
        matches!(
            e,
            Event::Title(_)
                | Event::Cwd(_)
                | Event::Clipboard(_)
                | Event::Notify { .. }
                | Event::Status(_)
                | Event::Bell
        )
    };
    // 从后往前走，每种只留第一次见到的（也就是最后一次发生的），一遍走完。
    let mut seen = Vec::new();
    let mut out: Vec<Event> = Vec::with_capacity(events.len().min(64));
    for event in events.into_iter().rev() {
        if keep_last(&event) {
            let kind = std::mem::discriminant(&event);
            if seen.contains(&kind) {
                continue;
            }
            seen.push(kind);
        }
        out.push(event);
    }
    out.reverse();
    out
}

/// 把一次历史回答按 [`HISTORY_CHUNK`] 分成几段，每段是第一行行号、行和后面还有没有行。
///
/// 至少一段，没有行时也回答一次，主程序才知道请求结束了。
fn history_chunks(mut start: u64, lines: Vec<Line>) -> Vec<(u64, Vec<Line>, bool)> {
    let mut chunks = Vec::new();
    let mut chunk = Vec::new();
    let mut size = 0;
    for line in lines {
        let len = line.encoded_len();
        if !chunk.is_empty() && size + len > HISTORY_CHUNK {
            let n = chunk.len() as u64;
            chunks.push((start, std::mem::take(&mut chunk), true));
            start += n;
            size = 0;
        }
        size += len;
        chunk.push(line);
    }
    chunks.push((start, chunk, false));
    chunks
}

/// 裸换行→回车换行（ONLCR）的转换状态：没有伪终端，行规程不会把子进程输出的 `\n`
/// 变成 `\r\n`，光标换行不回列首，多行输出呈阶梯状（真机矩阵 #1 阶梯偏移的根因，
/// 2026-12-10）。上一个字节是 `\r` 时，随后的 `\n` 原样放行（本来就是 CRLF），
/// 其余 `\n` 前插一个 `\r`。
#[derive(Default)]
struct Onlcr {
    /// 上一个原始字节是 `\r`。
    prev_cr: bool,
}

impl Onlcr {
    /// 把 `bytes` 转换后追加进 `out`（调用方复用的暂存）。
    fn push(&mut self, bytes: &[u8], out: &mut Vec<u8>) {
        for &byte in bytes {
            if byte == b'\n' && !self.prev_cr {
                out.push(b'\r');
            }
            out.push(byte);
            self.prev_cr = byte == b'\r';
        }
    }
}

/// 把 `bytes` 一段一段经过 [`Onlcr`] 转换后交给终端仿真 `term`，这一轮的工作量
/// `total` 达到 [`READ_BUDGET`] 时停下，返回交出去的字节数（按原始字节计）。
fn feed(tab: &mut Tab, bytes: &[u8], total: &mut usize) -> usize {
    let mut fed = 0;
    for piece in bytes.chunks(FEED_PIECE) {
        if *total >= READ_BUDGET {
            break;
        }
        tab.onlcr.push(piece, &mut tab.converted);
        tab.term.feed(&tab.converted);
        tab.converted.clear();
        fed += piece.len();
        *total += piece.len() + tab.term.take_work();
    }
    fed
}

/// 把子进程现有的输出交给终端仿真，读到结尾时标记 [`Tab::eof`]。
fn read_output(tab: &mut Tab, buf: &mut [u8]) {
    if feed_output(tab, buf) {
        // 没人写了，没写进去的输入也不用再写；不再放进 poll，避免反复报告挂断。
        tab.eof = true;
        tab.input.clear();
    }
}

/// 把子进程现有的输出交给终端仿真，一轮的工作量最多 [`READ_BUDGET`]；读到了还没处理的留在
/// [`Tab::unfed`]，下一轮先处理。返回是否读到了结尾。
fn feed_output(tab: &mut Tab, buf: &mut [u8]) -> bool {
    let mut total = 0;
    if !tab.unfed.is_empty() {
        let pending = std::mem::take(&mut tab.unfed);
        let fed = feed(tab, &pending, &mut total);
        if fed < pending.len() {
            tab.unfed = pending[fed..].to_vec();
            return false;
        }
    }
    while total < READ_BUDGET {
        let n = match tab.output.read(buf) {
            Ok(n) => n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            // 没有输出（非阻塞）或者管道已经不在了：下一轮再看。
            Err(_) => break,
        };
        if n == 0 {
            return true;
        }
        let fed = feed(tab, &buf[..n], &mut total);
        tab.unfed.extend_from_slice(&buf[fed..n]);
    }
    false
}

/// 把待写的输入尽量写进 shell，写不进去的部分留在缓冲里。
fn write_input(tab: &mut Tab) {
    while !tab.input.is_empty() {
        let result = match tab.stdin.as_mut() {
            Some(stdin) => stdin.write(tab.input.bytes()),
            None => break,
        };
        match result {
            Ok(0) => break,
            Ok(n) => tab.input.advance(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            // 对端把标准输入关了：再写也不会成功，停止尝试。
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
                tab.stdin = None;
                tab.input.clear();
                break;
            }
            // 写不进去（非阻塞，管道满）：等下一轮 poll 报告可写。
            Err(_) => break,
        }
    }
}

/// 把终端最近的输出写进新建时给的文件（[`ToHelper::Spawn`] 的 `record`）；没给文件时什么也不做。
///
/// 先写临时文件再改名，读的一方不会读到写了一半的内容；没有可写的内容时删掉文件。
fn record(tab: &Tab) {
    let Some(path) = &tab.record else {
        return;
    };
    let bytes = tab.term.recent_output();
    if bytes.is_empty() {
        remove(path);
        return;
    }
    let partial = path.with_extension("partial");
    let parent = path.parent().map_or(Ok(()), std::fs::create_dir_all);
    let result = parent
        .and_then(|()| std::fs::write(&partial, &bytes))
        .and_then(|()| std::fs::rename(&partial, path));
    if let Err(error) = result {
        eprintln!("winc-pty: {}: {error}", path.display());
    }
}

/// 删掉保存的输出；本来就没有时不算失败。
fn remove(path: &std::path::Path) {
    if let Err(error) = std::fs::remove_file(path)
        && error.kind() != io::ErrorKind::NotFound
    {
        eprintln!("winc-pty: {}: {error}", path.display());
    }
}

/// 主程序发来的路径：按原样的字节。
fn path_of(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes))
}

/// 返回给终端的环境变量：主程序给的用户环境去掉 winc 自己用的变量，再设上终端相关的变量。
///
/// 设上 `TERM`、`COLORTERM`、`TERM_PROGRAM`、`TERM_PROGRAM_VERSION` 和按尺寸算的
/// `COLUMNS`、`LINES`；没有任何 `LANG`、`LC_ALL`、`LC_CTYPE` 时补一个只声明 UTF-8 编码的
/// `LC_CTYPE`；`HOME`、`PATH` 缺失时兜底（应用进程的 env 由 P1 的胶水链设置，这里只是防御）。
fn environment(env: Vec<(Vec<u8>, Vec<u8>)>, size: Size) -> Vec<(Vec<u8>, Vec<u8>)> {
    // 集成脚本读取的设置（脚本本身不注入，变量透传无害）。
    const SCRIPT_VARS: &[&[u8]] = &[b"WINC_PROMPT", b"WINC_PYTHON", b"WINC_PYTHON_ENV"];
    const REPLACED: &[&[u8]] = &[
        b"TERM",
        b"COLORTERM",
        b"TERM_PROGRAM",
        b"TERM_PROGRAM_VERSION",
        b"COLUMNS",
        b"LINES",
    ];
    let mut env: Vec<_> = env
        .into_iter()
        .filter(|(key, _)| {
            !REPLACED.contains(&&key[..])
                && (!key.starts_with(b"WINC_") || SCRIPT_VARS.contains(&&key[..]))
        })
        .collect();
    if !env
        .iter()
        .any(|(k, _)| matches!(&k[..], b"LANG" | b"LC_ALL" | b"LC_CTYPE"))
    {
        env.push((b"LC_CTYPE".to_vec(), b"C.UTF-8".to_vec()));
    }
    if !env.iter().any(|(k, _)| k == b"HOME") {
        env.push((b"HOME".to_vec(), b"/".to_vec()));
    }
    if !env.iter().any(|(k, _)| k == b"PATH") {
        env.push((
            b"PATH".to_vec(),
            b"/system/bin:/system/xbin:/vendor/bin".to_vec(),
        ));
    }
    env.extend([
        (b"TERM".to_vec(), b"xterm-256color".to_vec()),
        (b"COLORTERM".to_vec(), b"truecolor".to_vec()),
        (b"TERM_PROGRAM".to_vec(), b"winc".to_vec()),
        (
            b"TERM_PROGRAM_VERSION".to_vec(),
            winc_version::VERSION.as_bytes().to_vec(),
        ),
        (b"COLUMNS".to_vec(), size.cols.to_string().into_bytes()),
        (b"LINES".to_vec(), size.rows.to_string().into_bytes()),
    ]);
    env
}

fn lookup<'a>(env: &'a [(Vec<u8>, Vec<u8>)], key: &[u8]) -> Option<&'a [u8]> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| &v[..])
}

/// 返回程序的路径：带 `/` 的原样用，否则取 `PATH` 中第一个可执行的文件。
///
/// 没有 `PATH` 时按系统的缺省目录查找（[`environment`] 保证有，这里再兜底一次）。
fn resolve(program: &[u8], env: &[(Vec<u8>, Vec<u8>)]) -> Option<Vec<u8>> {
    use std::os::unix::fs::PermissionsExt;

    if program.contains(&b'/') {
        return Some(program.to_vec());
    }
    let path = lookup(env, b"PATH").unwrap_or(b"/system/bin:/system/xbin:/vendor/bin");
    path.split(|&b| b == b':')
        .filter(|dir| !dir.is_empty())
        .map(|dir| [dir, b"/", program].concat())
        .find(|candidate| {
            std::fs::metadata(OsStr::from_bytes(candidate))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

/// 字节按原样转成 `OsString`（Unix 上路径、环境变量不必是 UTF-8）。
fn os_string(bytes: &[u8]) -> OsString {
    OsString::from_vec(bytes.to_vec())
}

/// 子进程的退出码：被信号终止时为 128 加信号编号（协议的约定）。
fn exit_code(status: &std::process::ExitStatus) -> i32 {
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(0))
}

/// 结束 `pid` 所在的进程组和它自己：先对进程组发信号（setsid 后子进程自成进程组，整组一起
/// 结束），组不存在时对进程本身发。
fn kill_tree(pid: u32, signal: libc::c_int) {
    let pid = pid as libc::pid_t;
    unsafe {
        if libc::kill(-pid, signal) == -1 {
            libc::kill(pid, signal);
        }
    }
}

/// 返回 `parent` 的子进程编号：扫描 `/proc/*/stat` 的父进程字段。
///
/// Ctrl+C 时用它找出 shell 正在运行的命令（shell 阻塞在 wait 上，收不到信号也不会死）。
fn child_pids(parent: u32) -> Vec<u32> {
    let mut found = Vec::new();
    let Ok(dir) = std::fs::read_dir("/proc") else {
        return found;
    };
    for entry in dir.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        // 进程名可以含空格和右括号：从最后一个右括号之后取状态和父进程两个字段。
        let Some((_, rest)) = stat.rsplit_once(')') else {
            continue;
        };
        let mut fields = rest.split_whitespace();
        let _state = fields.next();
        if let Some(ppid) = fields.next().and_then(|field| field.parse::<u32>().ok())
            && ppid == parent
        {
            found.push(pid);
        }
    }
    found
}

/// Ctrl+C：结束 shell 正在运行的命令（shell 的子进程），shell 本身继续。
fn interrupt(shell: u32) {
    for pid in child_pids(shell) {
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGINT);
        }
    }
}

fn pollfd(fd: i32, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

/// 等待描述符上的事件；被信号打断时再等。
fn poll(fds: &mut [libc::pollfd], timeout: i32) -> io::Result<()> {
    loop {
        // 超时 -1 表示一直等待；0 表示立即返回。
        let result =
            unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if result == -1 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        return Ok(());
    }
}

/// 把描述符设为非阻塞。
fn set_nonblock(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags != -1 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_accumulates_and_enter_submits() {
        let mut line = LineEdit::default();
        let typed = line.key(b"echo hi");
        assert_eq!(typed.shell, Vec::<u8>::new());
        assert_eq!(typed.echo, b"echo hi".to_vec());
        assert_eq!(typed.action, Action::None);
        let typed = line.key(b"\r");
        assert_eq!(typed.shell, b"echo hi\n".to_vec());
        assert_eq!(typed.echo, b"\r\n".to_vec());
        assert!(line.pending.is_empty());
    }

    #[test]
    fn backspace_erases_wide_chars_by_width() {
        let mut line = LineEdit::default();
        line.key("中".as_bytes());
        let typed = line.key(b"\x7f");
        // 中文占两格：擦两格。
        assert_eq!(typed.echo, b"\x08 \x08\x08 \x08".to_vec());
        assert!(line.pending.is_empty());
        let typed = line.key(b"\x7f");
        assert_eq!(typed.echo, Vec::<u8>::new());
    }

    #[test]
    fn ctrl_c_discards_line_and_interrupts() {
        let mut line = LineEdit::default();
        line.key(b"abo");
        let typed = line.key(b"\x03");
        assert_eq!(typed.echo, b"^C\r\n".to_vec());
        assert_eq!(typed.shell, Vec::<u8>::new());
        assert_eq!(typed.action, Action::Interrupt);
        assert!(line.pending.is_empty());
    }

    #[test]
    fn ctrl_d_ends_input_only_on_empty_line() {
        let mut line = LineEdit::default();
        line.key(b"a");
        assert_eq!(line.key(b"\x04").action, Action::None);
        line.key(b"\x7f");
        assert_eq!(line.key(b"\x04").action, Action::Eof);
    }

    #[test]
    fn ctrl_u_erases_the_whole_line() {
        let mut line = LineEdit::default();
        line.key(b"ab\xe4\xb8\xad");
        let typed = line.key(b"\x15");
        // a、b 各一格，中文两格：中、b、a 依次擦除。
        assert_eq!(
            typed.echo,
            b"\x08 \x08\x08 \x08\x08 \x08\x08 \x08".to_vec()
        );
        assert!(line.pending.is_empty());
    }

    #[test]
    fn escape_sequences_are_dropped_even_split() {
        let mut line = LineEdit::default();
        assert_eq!(line.key(b"\x1b[A").echo, Vec::<u8>::new());
        // 序列分两段到达：进度跨段保留。
        line.key(b"\x1b");
        assert_eq!(line.key(b"[1;2D").echo, Vec::<u8>::new());
        assert!(line.pending.is_empty());
        assert_eq!(line.key(b"\x1bOP").echo, Vec::<u8>::new());
        // 丢弃后回到正常输入。
        let typed = line.key(b"x");
        assert_eq!(typed.echo, b"x".to_vec());
    }

    #[test]
    fn environment_replaces_terminal_vars_and_adds_fallbacks() {
        let size = Size {
            cols: 87,
            rows: 24,
            ..Size::default()
        };
        let given = vec![
            (b"TERM".to_vec(), b"dumb".to_vec()),
            (b"COLUMNS".to_vec(), b"20".to_vec()),
            (b"WINC_PROMPT".to_vec(), b"0".to_vec()),
            (b"HOME".to_vec(), b"/data/home".to_vec()),
        ];
        let env = environment(given, size);
        let find = |name: &[u8]| lookup(&env, name).map(<[u8]>::to_vec);
        assert_eq!(find(b"TERM").as_deref(), Some(&b"xterm-256color"[..]));
        assert_eq!(find(b"COLORTERM").as_deref(), Some(&b"truecolor"[..]));
        assert_eq!(find(b"TERM_PROGRAM").as_deref(), Some(&b"winc"[..]));
        assert_eq!(
            find(b"TERM_PROGRAM_VERSION").as_deref(),
            Some(winc_version::VERSION.as_bytes())
        );
        assert_eq!(find(b"COLUMNS").as_deref(), Some(&b"87"[..]));
        assert_eq!(find(b"LINES").as_deref(), Some(&b"24"[..]));
        assert_eq!(find(b"LC_CTYPE").as_deref(), Some(&b"C.UTF-8"[..]));
        // 给过的 HOME 保留，缺的 PATH 用系统目录。
        assert_eq!(find(b"HOME").as_deref(), Some(&b"/data/home"[..]));
        assert_eq!(
            find(b"PATH").as_deref(),
            Some(&b"/system/bin:/system/xbin:/vendor/bin"[..])
        );
        // 集成脚本用的变量透传。
        assert_eq!(find(b"WINC_PROMPT").as_deref(), Some(&b"0"[..]));
    }

    #[test]
    fn environment_falls_back_to_root_home() {
        let env = environment(Vec::new(), Size::default());
        assert_eq!(lookup(&env, b"HOME"), Some(&b"/"[..]));
        assert!(lookup(&env, b"LANG").is_none());
        assert_eq!(lookup(&env, b"LC_CTYPE"), Some(&b"C.UTF-8"[..]));
    }

    #[test]
    fn resolve_searches_path_and_keeps_absolute() {
        let env = vec![(b"PATH".to_vec(), b"/bin:/usr/bin".to_vec())];
        assert_eq!(resolve(b"sh", &env), Some(b"/bin/sh".to_vec()));
        assert_eq!(resolve(b"/x/y/z", &env), Some(b"/x/y/z".to_vec()));
        assert_eq!(resolve(b"definitely-not-a-command-qzx", &env), None);
    }

    #[test]
    fn admit_accepts_whole_paste_or_nothing() {
        let mut pasting = None;
        assert!(admit(&mut pasting, 0, 10, 0));
        assert_eq!(pasting, None);
        assert!(admit(&mut pasting, 0, 10, 30));
        assert_eq!(pasting, Some(true));
        assert!(admit(&mut pasting, 20, 10, 20));
        assert!(admit(&mut pasting, 30, 10, 0));
        assert_eq!(pasting, None);
        let mut pasting = None;
        assert!(!admit(&mut pasting, MAX_PENDING_INPUT, 10, 0));
    }

    /// 裸 `\n` 前插 `\r`，`\r\n` 原样通过——没有伪终端时的 ONLCR。
    #[test]
    fn onlcr_inserts_cr_before_bare_lf() {
        let mut onlcr = Onlcr::default();
        let mut out = Vec::new();
        onlcr.push(b"ab\ncd\r\nef\n", &mut out);
        assert_eq!(out, b"ab\r\ncd\r\nef\r\n".to_vec());
    }

    /// `\r\n` 分段到达（`\r` 在段尾、`\n` 在下一段头）时不重复插 `\r`。
    #[test]
    fn onlcr_keeps_crlf_across_chunk_boundaries() {
        let mut onlcr = Onlcr::default();
        let mut out = Vec::new();
        onlcr.push(b"x\r", &mut out);
        onlcr.push(b"\ny\r\n", &mut out);
        assert_eq!(out, b"x\r\ny\r\n".to_vec());
        // `\r` 后面不是 `\n`：照常放行，状态只看最后一个字节。
        onlcr.push(b"\rz\n", &mut out);
        assert_eq!(out, b"x\r\ny\r\n\rz\r\n".to_vec());
    }
}
