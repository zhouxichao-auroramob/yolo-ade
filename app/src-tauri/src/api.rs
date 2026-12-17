//! 给主 agent 和子任务用的本机接口：只听 127.0.0.1，带随机口令。它们在终端里跑 ade 命令（curl 过来）：
//! 主 agent 看角色、派活（开子任务）、看子任务进展、让子任务返工；子任务做完交回、卡住提问。
//! 端口和口令写在 ~/.yolo/ade/run/api.env（只有自己能读），ade 命令放在 ~/.yolo/ade/bin。

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;

type Handler = dyn Fn(&str, &HashMap<String, String>) -> Result<String, String> + Send + Sync;

const ADE: &str = r#"#!/bin/bash
# YOLO ADE 的派活命令（ADE 每次启动时生成，别手改）
. "$HOME/.yolo/ade/run/api.env" 2>/dev/null || { echo "ADE 没在运行"; exit 1; }
call() { local p=$1; shift; curl -s --max-time 180 -H "X-Token: $TOKEN" --data-urlencode "task=${YADE_TASK:-}" "$@" "http://127.0.0.1:$PORT/$p" || echo "连不上 ADE"; echo; }
case "$1" in
  roles) call roles ;;
  dispatch) shift; pos=(); model=; effort=
    while [ $# -gt 0 ]; do case "$1" in --model) model=$2; shift 2 ;; --effort) effort=$2; shift 2 ;; *) pos+=("$1"); shift ;; esac; done
    [ ${#pos[@]} -ge 2 ] || { echo '用法：ade dispatch <角色> "<要做的事>" "<短标题>" [--model <型号>] [--effort <档位>]'; exit 1; }
    call dispatch --data-urlencode "role=${pos[0]}" --data-urlencode "prompt=${pos[1]}" --data-urlencode "title=${pos[2]:-}" --data-urlencode "model=$model" --data-urlencode "effort=$effort" ;;
  models) call models ;;
  review) shift; pos=(); by=; model=; effort=
    while [ $# -gt 0 ]; do case "$1" in --by) by=$2; shift 2 ;; --model) model=$2; shift 2 ;; --effort) effort=$2; shift 2 ;; *) pos+=("$1"); shift ;; esac; done
    call review --data-urlencode "id=${pos[0]:-}" --data-urlencode "focus=${pos[1]:-}" --data-urlencode "by=$by" --data-urlencode "model=$model" --data-urlencode "effort=$effort" ;;
  tasks) call tasks ;;
  read) [ -n "$2" ] || { echo '用法：ade read <编号> [行数]'; exit 1; }
    call read --data-urlencode "id=$2" --data-urlencode "lines=${3:-40}" ;;
  send) [ $# -ge 3 ] || { echo '用法：ade send <编号> "<话>"'; exit 1; }
    call send --data-urlencode "id=$2" --data-urlencode "text=$3" ;;
  done) [ -n "$2" ] || { echo '用法：ade done "<做了什么、怎么验证的>"'; exit 1; }
    call done --data-urlencode "text=$2" ;;
  ask) [ -n "$2" ] || { echo '用法：ade ask "<问题>"'; exit 1; }
    call ask --data-urlencode "text=$2" ;;
  progress) [ -n "$2" ] || { echo '用法：ade progress "<这一阶段做成了什么>"'; exit 1; }
    call progress --data-urlencode "text=$2" ;;
  *) cat <<'H'
主 agent 用：
ade roles                         有哪些角色、各用什么模型
ade dispatch <角色> "<要做的事>" "<短标题>" [--model <型号>] [--effort <档位>]
                                  开一个子任务交给这个角色（短标题 15 字内；简单的活可以用低一档的型号）
ade models                        子任务能用哪些型号、档位
ade review [<编号>] ["<重点>"] [--by claude|codex|gemini] [--model <型号>] [--effort <档位>]
                                  让另一个模型交叉评审这个人（不写编号就是审主任务自己）的产出；
                                  用户点名让哪个模型审就加 --by，不写按用户在 ADE 里选的
ade tasks                         派出去的子任务和状态
ade read <编号> [行数]             看某个子任务最近说了什么
ade send <编号> "<话>"             让子任务返工、补充说明、回答它的问题
子任务用：
ade done "<做了什么、怎么验证的>"   做完交回，主 agent 会验收
ade ask "<问题>"                   卡住了问主 agent
ade progress "<阶段成果>"          报一下这一阶段做成了什么（不用停下）
H
  ;;
esac
"#;

/// 起接口，写好端口口令和 ade 命令
pub fn serve(handler: Box<Handler>) -> anyhow::Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let token = uuid::Uuid::new_v4().simple().to_string();
    let root = yade_core::store::workspace_root();
    let run = root.join("run");
    std::fs::create_dir_all(&run)?;
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700))?;
    let env = run.join("api.env");
    std::fs::write(&env, format!("PORT={port}\nTOKEN={token}\n"))?;
    std::fs::set_permissions(&env, std::fs::Permissions::from_mode(0o600))?;
    // claude-hud 把 Claude 的用量快照写到这里（目录要先有）
    std::fs::create_dir_all(root.join("usage"))?;
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin)?;
    std::fs::write(bin.join("ade"), ADE)?;
    std::fs::set_permissions(bin.join("ade"), std::fs::Permissions::from_mode(0o755))?;

    let handler: &'static Handler = Box::leak(handler);
    let token: &'static str = Box::leak(token.into_boxed_str());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let _ = answer(stream, token, handler);
            });
        }
    });
    Ok(())
}

fn answer(mut stream: TcpStream, token: &str, handler: &Handler) -> std::io::Result<()> {
    let mut r = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let path = line.split_whitespace().nth(1).unwrap_or("/").trim_start_matches('/').to_string();
    let (mut len, mut ok) = (0usize, false);
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        let (k, v) = h.split_once(':').unwrap_or((&h, ""));
        match k.trim().to_ascii_lowercase().as_str() {
            "content-length" => len = v.trim().parse().unwrap_or(0).min(1 << 20),
            "x-token" => ok = v.trim() == token,
            _ => {}
        }
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let (code, text) = if !ok {
        ("403 Forbidden", "口令不对".to_string())
    } else {
        match handler(&path, &form(&String::from_utf8_lossy(&body))) {
            Ok(t) => ("200 OK", t),
            Err(e) => ("200 OK", format!("出错了：{e}")),
        }
    };
    write!(stream, "HTTP/1.1 {code}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}", text.len())
}

/// a=1&b=%E4%B8%AD → {a: 1, b: 中}
fn form(s: &str) -> HashMap<String, String> {
    s.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_form() {
        let f = form("role=%E7%A0%94%E5%8F%91&prompt=a+b%26c%3D1&x=%");
        assert_eq!(f["role"], "研发");
        assert_eq!(f["prompt"], "a b&c=1");
        assert_eq!(f["x"], "%");
    }
}
