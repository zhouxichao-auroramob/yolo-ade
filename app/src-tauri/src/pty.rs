//! 内置终端：用伪终端启动 CLI，输出通过事件推给界面里的 xterm，键盘输入原样写回。
//! 通过用户的登录 shell 启动，环境变量、代理、PATH 都和在终端里一样。

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// 每个终端保留最近这么多输出，界面重新打开时用来重放。
const SCROLLBACK: usize = 512 * 1024;

/// 已经推给界面的输出，和推了几段（seq）。界面先拿快照，再只接 seq 更大的事件，不重不漏。
#[derive(Default)]
struct Scroll {
    text: String,
    seq: u64,
    /// 最后一次有输出的时间（毫秒），看它是在干活还是停下来了
    last: i64,
    /// 最后一次往里打字的时间
    input: i64,
    /// 输入框里打了字还没回车（半句话）：ADE 自动发的进展别打进去拼成一句
    draft: bool,
    /// 按终端的规矩把输出画出来的屏幕：Claude、Codex 会挪光标重画，只去掉颜色码会把几次重画拼成乱码
    screen: Option<vt100::Parser>,
}

/// 往终端里写了 data 之后，输入框里还有没有没回车的半句话。
/// 回车 / Ctrl-C / Ctrl-U / 单按 Esc：清了或交了；打了能看见的字（方向键这类控制序列不算）：有半句话
fn draft_after(prev: bool, data: &str) -> bool {
    if data.contains(['\r', '\n', '\x03', '\x15']) || data == "\x1b" {
        false
    } else if (data.starts_with("\x1b[200~") || !data.starts_with('\x1b')) && data.chars().any(|c| !c.is_control()) {
        // 粘贴进来的（括号粘贴）也算半句话
        true
    } else {
        prev
    }
}

fn size(n: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(n.max(1)).unwrap()
}

pub struct Session {
    writer: Box<dyn Write + Send>,
    master: Box<dyn MasterPty + Send>,
    child: Box<dyn Child + Send + Sync>,
    scroll: Arc<Mutex<Scroll>>,
    /// 这个终端几点起的（毫秒）
    started: i64,
}

#[derive(Default)]
pub struct Terminals {
    sessions: Mutex<HashMap<String, Session>>,
}

#[derive(Clone, Serialize)]
struct Output<'a> {
    id: &'a str,
    data: &'a str,
    seq: u64,
}

#[derive(Clone, Serialize)]
struct Exit<'a> {
    id: &'a str,
}

/// 把字节切成合法的 UTF-8：末尾被截断的半个字留到下一次。
fn take_utf8(carry: &mut Vec<u8>) -> String {
    match std::str::from_utf8(carry) {
        Ok(s) => {
            let s = s.to_string();
            carry.clear();
            s
        }
        Err(e) if e.error_len().is_none() => {
            let ok = e.valid_up_to();
            let s = String::from_utf8_lossy(&carry[..ok]).to_string();
            carry.drain(..ok);
            s
        }
        Err(_) => {
            let s = String::from_utf8_lossy(carry).to_string();
            carry.clear();
            s
        }
    }
}

pub struct Running {
    pub id: String,
    pub alive: bool,
}

pub struct Launch {
    pub id: String,
    /// 工作目录
    pub project: String,
    /// 在登录 shell 里执行的命令；参数通过环境变量传，避免引号问题
    pub script: String,
    pub env: Vec<(String, String)>,
}

fn command(l: &Launch) -> CommandBuilder {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut cmd = CommandBuilder::new(shell);
    cmd.args(["-l", "-i", "-c", &l.script]);
    cmd.cwd(&l.project);
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    // oh-my-zsh 到了检查更新的日子会先问一句 Y/n，没人答就一直停着，任务起不来：这里不让它问，用户自己的终端照旧
    cmd.env("DISABLE_AUTO_UPDATE", "true");
    for (k, v) in &l.env {
        cmd.env(k, v);
    }
    cmd
}

impl Terminals {
    pub fn start(&self, app: AppHandle, mut l: Launch) -> anyhow::Result<()> {
        // 派出去的人替哪个主任务干活：它往外发的消息，回信要回到主任务那边
        if let Some(main) = app.state::<crate::Shared>().store.tasks().into_iter().find(|t| t.id == l.id).and_then(|t| t.parent) {
            l.env.push(("YADE_MAIN".into(), main));
        }
        let pty = native_pty_system().openpty(PtySize { rows: 32, cols: 110, pixel_width: 0, pixel_height: 0 })?;
        let child = pty.slave.spawn_command(command(&l))?;
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader()?;
        let writer = pty.master.take_writer()?;
        let scroll = Arc::new(Mutex::new(Scroll { screen: Some(vt100::Parser::new(size(32), size(110), 0)), ..Default::default() }));

        let (id, sc) = (l.id.clone(), scroll.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 16 * 1024];
            let mut carry = Vec::new();
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                carry.extend_from_slice(&chunk[..n]);
                let text = take_utf8(&mut carry);
                if text.is_empty() {
                    continue;
                }
                let seq = {
                    let mut s = sc.lock().unwrap();
                    s.text.push_str(&text);
                    if let Some(p) = s.screen.as_mut() {
                        p.process(text.as_bytes());
                    }
                    if s.text.len() > SCROLLBACK {
                        let mut cut = s.text.len() - SCROLLBACK;
                        while !s.text.is_char_boundary(cut) {
                            cut += 1;
                        }
                        s.text.drain(..cut);
                    }
                    s.seq += 1;
                    s.last = yade_core::now_ms();
                    s.seq
                };
                let _ = app.emit("pty-output", Output { id: &id, data: &text, seq });
            }
            let _ = app.emit("pty-exit", Exit { id: &id });
        });

        let old = self.sessions.lock().unwrap().insert(
            l.id,
            Session { writer, master: pty.master, child, scroll, started: yade_core::now_ms() },
        );
        if let Some(s) = old {
            reap(s.child);
        }
        Ok(())
    }

    pub fn write(&self, id: &str, data: &str) -> anyhow::Result<()> {
        let mut map = self.sessions.lock().unwrap();
        let s = map.get_mut(id).ok_or_else(|| anyhow::anyhow!("终端已关闭"))?;
        {
            let mut sc = s.scroll.lock().unwrap();
            sc.input = yade_core::now_ms();
            sc.draft = draft_after(sc.draft, data);
        }
        s.writer.write_all(data.as_bytes())?;
        s.writer.flush()?;
        Ok(())
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> anyhow::Result<()> {
        let map = self.sessions.lock().unwrap();
        if let Some(s) = map.get(id) {
            s.master.resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })?;
            if let Some(p) = s.scroll.lock().unwrap().screen.as_mut() {
                p.set_size(size(rows), size(cols));
            }
        }
        Ok(())
    }

    /// 让它把整个屏幕重画一遍：改一下高度再改回来
    pub fn redraw(&self, id: &str) {
        let size = self.sessions.lock().unwrap().get(id).and_then(|s| s.master.get_size().ok());
        let Some(PtySize { rows, cols, .. }) = size else { return };
        let _ = self.resize(id, cols, rows.saturating_sub(1));
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = self.resize(id, cols, rows);
    }

    /// 这个终端到目前为止的输出和对应的 seq，用于界面重放。
    pub fn snapshot(&self, id: &str) -> Option<(String, u64)> {
        let map = self.sessions.lock().unwrap();
        let s = map.get(id)?.scroll.lock().unwrap();
        Some((s.text.clone(), s.seq))
    }

    /// 还开着没有、最后一次输出是什么时候
    pub fn activity(&self, id: &str) -> Option<(bool, i64)> {
        let mut map = self.sessions.lock().unwrap();
        let s = map.get_mut(id)?;
        let alive = matches!(s.child.try_wait(), Ok(None));
        let last = s.scroll.lock().unwrap().last;
        Some((alive, last))
    }

    /// 输入框里有打了一半、没回车的话（10 分钟内打的；更早的多半已经删掉或不要了）
    pub fn has_draft(&self, id: &str) -> bool {
        let map = self.sessions.lock().unwrap();
        map.get(id).is_some_and(|s| {
            let sc = s.scroll.lock().unwrap();
            sc.draft && yade_core::now_ms() - sc.input < 600_000
        })
    }

    /// 最后一次往里打字是什么时候（用户打的或 ADE 打的）
    pub fn last_input(&self, id: &str) -> Option<i64> {
        let map = self.sessions.lock().unwrap();
        let t = map.get(id)?.scroll.lock().unwrap().input;
        (t > 0).then_some(t)
    }

    /// 最近的输出，去掉颜色和光标控制，只留最后 n 行有字的
    /// 屏幕上现在显示的最后 n 行（不算空行）
    pub fn tail(&self, id: &str, n: usize) -> Option<String> {
        let shown = {
            let map = self.sessions.lock().unwrap();
            let s = map.get(id)?.scroll.lock().unwrap();
            s.screen.as_ref().map(|p| p.screen().contents())
        };
        let plain = match shown {
            Some(t) => t,
            None => strip_ansi(&self.snapshot(id)?.0),
        };
        let lines: Vec<&str> = plain.lines().map(str::trim_end).filter(|l| !l.trim().is_empty()).collect();
        Some(lines[lines.len().saturating_sub(n)..].join("\n"))
    }

    /// CLI 自己在输入框里放的灰字提示（Claude Code 一轮做完会猜你下一句，灰色显示在 ❯ 后面，按 Tab 填进去）。
    /// 只认两条横线中间那个输入框：❯ 后面全是暗色字（第一个字上可能压着光标）；你打了字（亮色）就没有
    pub fn ghost(&self, id: &str) -> Option<String> {
        let map = self.sessions.lock().unwrap();
        let sc = map.get(id)?.scroll.lock().unwrap();
        ghost_of(sc.screen.as_ref()?.screen())
    }

    pub fn started(&self, id: &str) -> Option<i64> {
        Some(self.sessions.lock().unwrap().get(id)?.started)
    }

    /// 终端里最外层那个进程（登录 shell）的编号
    pub fn pid(&self, id: &str) -> Option<u32> {
        self.sessions.lock().unwrap().get(id)?.child.process_id()
    }

    pub fn list(&self) -> Vec<Running> {
        let mut map = self.sessions.lock().unwrap();
        map.iter_mut()
            .map(|(id, s)| Running { alive: matches!(s.child.try_wait(), Ok(None)), id: id.clone() })
            .collect()
    }

    /// 结束一个终端里的进程
    pub fn kill(&self, id: &str) {
        if let Some(s) = self.sessions.lock().unwrap().remove(id) {
            reap(s.child);
        }
    }

    pub fn kill_all(&self) {
        for (_, s) in self.sessions.lock().unwrap().drain() {
            reap(s.child);
        }
    }
}

/// 关掉一个终端：结束进程，再等它退出、收走（不 wait 的话它变成僵尸进程一直挂着，
/// Claude 的 ~/.claude/sessions/<pid>.json 看着还「活着」，ADE 以为这个对话还在别的终端开着，就不让接上了）
fn reap(mut child: Box<dyn Child + Send + Sync>) {
    let _ = child.kill();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// 去掉终端控制序列（颜色、光标移动、标题），\r 当换行
pub fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\x1b' => match it.next() {
                // CSI：ESC [ 参数 字母。光标右移（C）当成空格，很多界面用它代替空格
                Some('[') => {
                    let mut arg = String::new();
                    while let Some(x) = it.next() {
                        if ('@'..='~').contains(&x) {
                            if x == 'C' {
                                out.extend(std::iter::repeat(' ').take(arg.parse::<usize>().unwrap_or(1).min(200)));
                            }
                            break;
                        }
                        arg.push(x);
                    }
                }
                // OSC：ESC ] … BEL 或 ESC \
                Some(']') => {
                    while let Some(x) = it.next() {
                        if x == '\x07' || (x == '\x1b' && it.peek() == Some(&'\\')) {
                            if x == '\x1b' {
                                it.next();
                            }
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' => {
                if it.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redraws_become_the_final_screen() {
        // 先画「Working… (3s)」，光标回到行首擦掉重画成别的：屏幕上只剩最后画的
        let mut p = vt100::Parser::new(size(5), size(40), 0);
        p.process("› 你好\r\n• Working… (3s)\r\x1b[2K• enter to confirm · esc to close".as_bytes());
        assert_eq!(p.screen().contents().trim_end(), "› 你好\n• enter to confirm · esc to close");
    }

    #[test]
    fn strips_terminal_codes() {
        assert_eq!(strip_ansi("\x1b[1;32mok\x1b[0m\r\nnext\x1b]0;title\x07!\rover"), "ok\nnext!\nover");
        assert_eq!(strip_ansi("Accessing\x1b[1Cworkspace\x1b[3Cok"), "Accessing workspace   ok");
    }

    /// 走和真实启动一样的路径：登录 shell、工作目录、环境变量传参（带引号和中文也不会坏）
    #[test]
    fn tracks_half_typed_input() {
        assert!(draft_after(false, "帮我看"));
        assert!(draft_after(true, "\x1b[A"));
        assert!(!draft_after(true, "\r"));
        assert!(!draft_after(true, "\x15"));
        assert!(draft_after(false, "\x1b[200~粘进来的一段\x1b[201~"));
        assert!(!draft_after(true, "\x1b"));
        assert!(!draft_after(false, "\x1b[B"));
    }

    #[test]
    fn launches_through_login_shell() {
        let l = Launch {
            id: "t".into(),
            project: "/tmp".into(),
            script: r#"printf '%s|%s' "$PWD" "$YADE_PROMPT""#.into(),
            env: vec![("YADE_PROMPT".into(), r#"看一下 "登录" 接口 $HOME"#.into())],
        };
        let pty = native_pty_system().openpty(PtySize { rows: 24, cols: 200, pixel_width: 0, pixel_height: 0 }).unwrap();
        let mut child = pty.slave.spawn_command(command(&l)).unwrap();
        drop(pty.slave);
        let mut reader = pty.master.try_clone_reader().unwrap();
        // 和真实代码一样边跑边读；macOS 上进程退出后再读会丢掉缓冲
        let read = std::thread::spawn(move || {
            let (mut out, mut buf) = (Vec::new(), [0u8; 4096]);
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n]);
            }
            out
        });
        child.wait().unwrap();
        drop(pty.master);
        let out = read.join().unwrap();
        let out = String::from_utf8_lossy(&out);
        assert!(out.contains(r#"/tmp|看一下 "登录" 接口 $HOME"#) || out.contains(r#"/private/tmp|看一下 "登录" 接口 $HOME"#), "{out}");
    }

    #[test]
    fn keeps_half_characters_for_next_read() {
        let bytes = "中文".as_bytes();
        let mut carry = bytes[..4].to_vec(); // 「中」完整 + 「文」的第一个字节
        assert_eq!(take_utf8(&mut carry), "中");
        assert_eq!(carry.len(), 1);
        carry.extend_from_slice(&bytes[4..]);
        assert_eq!(take_utf8(&mut carry), "文");
        assert!(carry.is_empty());
    }
}

/// 见 Terminals::ghost
fn ghost_of(scr: &vt100::Screen) -> Option<String> {
        let (rows, cols) = scr.size();
        let (rows, cols): (u16, u16) = (rows.into(), cols.into());

        let row_text = |r: u16| (0..cols).filter_map(|c| scr.cell(r, c)).filter(|c| !c.is_wide_continuation()).map(|c| if c.has_contents() { c.contents() } else { " " }).collect::<String>();
        for r in (1..rows).rev() {
            let t = row_text(r);
            if !t.trim_start().starts_with('❯') {
                continue;
            }
            let above = (0..r).rev().map(row_text).find(|l| !l.trim().is_empty()).unwrap_or_default();
            if !(above.trim().chars().count() > 10 && above.trim().chars().all(|c| c == '─')) {
                return None;
            }
            // ❯ 后面的格子
            let start = (0..cols).find(|&c| scr.cell(r, c).is_some_and(|x| x.contents() == "❯"))? + 1;
            let cells: Vec<&vt100::Cell> = (start..cols).filter_map(|c| scr.cell(r, c)).filter(|c| !c.is_wide_continuation()).collect();
            let filled: Vec<&&vt100::Cell> = cells.iter().filter(|c| c.has_contents() && !c.contents().trim().is_empty()).collect();
            if filled.len() < 2 || !filled.iter().skip(1).all(|c| c.dim()) || !(filled[0].dim() || filled[0].inverse()) {
                return None;
            }
            let text: String = cells.iter().map(|c| if c.has_contents() { c.contents() } else { " " }).collect();
            let text = text.trim().to_string();
            return (!text.is_empty() && text.chars().count() <= 80).then_some(text);
        }
        None
}

#[cfg(test)]
mod ghost_tests {
    fn screen(bytes: &[u8]) -> vt100::Parser {
        let mut p = vt100::Parser::new(super::size(40), super::size(120), 0);
        p.process(bytes);
        p
    }
    #[test]
    fn reads_dim_suggestion_not_typed_text() {
        let rule = "─".repeat(60);
        let ghost = format!("hello\r\n{rule}\r\n❯\u{a0}\x1b[2m看一下第二段写的是什么\x1b[m\r\n{rule}\r\n");
        assert_eq!(super::ghost_of(screen(ghost.as_bytes()).screen()).as_deref(), Some("看一下第二段写的是什么"));
        let typed = format!("hello\r\n{rule}\r\n❯ 我自己打的字\r\n{rule}\r\n");
        assert_eq!(super::ghost_of(screen(typed.as_bytes()).screen()), None);
        let empty = format!("hello\r\n{rule}\r\n❯\u{a0}\r\n{rule}\r\n");
        assert_eq!(super::ghost_of(screen(empty.as_bytes()).screen()), None);
    }
    /// 真 Claude Code 终端录下来的输出：YADE_GHOST_RAW=<文件> cargo test ghost_real -- --ignored
    #[test]
    #[ignore]
    fn ghost_real() {
        let raw = std::fs::read(std::env::var("YADE_GHOST_RAW").unwrap()).unwrap();
        let g = super::ghost_of(screen(&raw).screen());
        println!("ghost = {g:?}");
        assert!(g.is_some());
    }
}
