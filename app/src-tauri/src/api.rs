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
  # 两台 Mac 同步（另一台 ADE 通过 SSH 调）：导出这台的快照 / 应用一批改动（文件放在 run/sync 下）
  sync-export) p=$(call sync-export); [ -f "$p" ] && cat "$p" || { echo "$p" >&2; exit 1; } ;;
  sync-keys) call sync-keys --data-urlencode "id=$2" --data-urlencode "home=$3" ;;
  sync-quiet) call sync-quiet --data-urlencode "id=$2" ;;
  sync-apply) [ -f "$2" ] || { echo "用法：ade sync-apply <文件>"; exit 1; }; call sync-apply --data-urlencode "file=$2" ;;
  dispatch) shift; pos=(); model=; effort=
    while [ $# -gt 0 ]; do case "$1" in --model) model=$2; shift 2 ;; --effort) effort=$2; shift 2 ;; *) pos+=("$1"); shift ;; esac; done
    [ ${#pos[@]} -ge 2 ] || { echo '用法：ade dispatch <角色> "<要做的事>" "<短标题>" [--model <型号>] [--effort <档位>]'; exit 1; }
    call dispatch --data-urlencode "role=${pos[0]}" --data-urlencode "prompt=${pos[1]}" --data-urlencode "title=${pos[2]:-}" --data-urlencode "model=$model" --data-urlencode "effort=$effort" ;;
  models) call models ;;
  ui) call ui ;;
  review) shift; pos=(); by=; model=; effort=; pf=
    while [ $# -gt 0 ]; do case "$1" in -h|--help) echo '用法：ade review [<编号>] ["<重点>"] [--prompt-file <文件>] [--by claude|codex|gemini] [--model <型号>] [--effort <档位>]；不写编号就是审你自己这个任务，不写 --by 就用用户选的评审模型'; exit 0 ;; --prompt-file) pf=$2; shift 2 ;; --by) by=$2; shift 2 ;; --model) model=$2; shift 2 ;; --effort) effort=$2; shift 2 ;; *) pos+=("$1"); shift ;; esac; done
    f=${pos[1]:-}; if [ -n "$pf" ]; then [ -r "$pf" ] || { echo "读不到 $pf"; exit 1; }; f="$f"$'\n'"$(cat "$pf")"; fi
    call review --data-urlencode "id=${pos[0]:-}" --data-urlencode "focus=$f" --data-urlencode "by=$by" --data-urlencode "model=$model" --data-urlencode "effort=$effort" ;;
  tasks) call tasks ;;
  read) [ -n "$2" ] || { echo '用法：ade read <编号> [行数]'; exit 1; }
    call read --data-urlencode "id=$2" --data-urlencode "lines=${3:-40}" ;;
  send) [ $# -ge 3 ] || { echo '用法：ade send <编号> "<话>"'; exit 1; }
    call send --data-urlencode "id=$2" --data-urlencode "text=$3" ;;
  done) [ -n "$2" ] || { echo '用法：ade done "<做了什么、怎么验证的>"'; exit 1; }
    call done --data-urlencode "text=$2" ;;
  ask) [ -n "$2" ] || { echo '用法：ade ask "<问题>"'; exit 1; }
    call ask --data-urlencode "text=$2" ;;
  # 接待的处理进程请用户拍板 / 告诉用户一声：先在 ADE 里显示。没递到就报错退出，让它改走原来的渠道
  owner) shift; pos=(); options=; why=; from=; who=; fyi=; reply=
    while [ $# -gt 0 ]; do case "$1" in --options) options=$2; shift 2 ;; --why) why=$2; shift 2 ;; --from) from=$2; shift 2 ;; --who) who=$2; shift 2 ;; --reply) reply=$2; shift 2 ;; --fyi) fyi=1; shift ;; -*) pos=(); break ;; *) pos+=("$1"); shift ;; esac; done
    [ -n "${pos[0]:-}" ] || { echo '用法：ade owner "<要主人定的一个问题>" --options "<推荐的选项>=<选了会怎样>|<另一个>=<选了会怎样>" [--why "<背景>"] [--from <消息编号>] [--who <提问人真名>] [--reply "<已经查清、定完后要一起回给对方的内容>"]；只是说一声：ade owner "<话>" --fyi'; exit 1; }
    r=$(YADE_TASK="${YADE_RECEPTION:-}" call owner --data-urlencode "text=${pos[0]}" --data-urlencode "options=$options" --data-urlencode "why=$why" --data-urlencode "from=$from" --data-urlencode "who=$who" --data-urlencode "reply=$reply" --data-urlencode "fyi=$fyi")
    echo "$r"; case "$r" in 已交给*) ;; *) exit 1 ;; esac ;;
  decided) [ $# -ge 3 ] || { echo '用法：ade decided <编号> "<用户选的那个选项；交给你办的事写发给对方的原话>" [--said "<用户以前定这件事的原话>"]；要等别人才能接着办的：ade decided <编号> --wait "<在等谁做什么，等到后你接着做什么>"'; exit 1; }
    [ "$3" = --wait ] && { call decided --data-urlencode "id=$2" --data-urlencode "wait=${4:-}"; exit; }
    said=; [ "${4:-}" = --said ] && said=${5:-}
    call decided --data-urlencode "id=$2" --data-urlencode "text=$3" --data-urlencode "said=$said" ;;
  msg) shift; g=; [ "${1:-}" = --group ] && { g=group:; shift; }
    [ $# -ge 2 ] || { echo '用法：ade msg <人> "<话>"，发到群里：ade msg --group <群名> "<话>"'; exit 1; }
    call msg --data-urlencode "to=$g$1" --data-urlencode "text=$2" ;;
  # 要用户输密码的命令：ADE 出卡片（电脑、手机都有），输好了才跑。先等一会儿，没输完就先回去，跑完 ADE 会叫它
  secret) [ "${2:-}" = --drop ] && { call secret-drop --data-urlencode "id=${3:-}"; exit; }
    if [ "${2:-}" = --wait ]; then id=${3:-}; else
      [ -n "${2:-}" ] && [ -n "${3:-}" ] || { echo "用法：ade secret \"<为什么要输、输哪个密码>\" '<命令>'；取结果：ade secret --wait <编号>；用不着了收掉卡片：ade secret --drop <编号>"; exit 1; }
      id=$(call secret-start --data-urlencode "why=$2" --data-urlencode "cmd=$3" --data-urlencode "cwd=$PWD" --data-urlencode "path=$PATH")
    fi
    [[ "$id" =~ ^[0-9a-f]{8}$ ]] || { echo "${id:-没写编号}"; exit 1; }
    end=$((SECONDS + 90)); r=WAIT
    while [ "$r" = WAIT ] && [ $SECONDS -lt $end ]; do r=$(call secret-wait --data-urlencode "id=$id"); done
    case "$r" in
      WAIT) echo "卡片已经在用户的电脑和手机上了（编号 ${id}），用户还没输完或命令还在跑。不用等、别反复来问：先做别的，或者说清楚在等什么就停下；跑完 ADE 会叫你，再用 ade secret --wait $id 取输出。用户自己在别处跑过了、或者用不着了：ade secret --drop $id 收掉卡片。" ;;
      DONE*) c=${r%%$'\n'*}; printf '%s\n' "${r#*$'\n'}"; c=${c#DONE }; [[ "$c" =~ ^[0-9]+$ ]] || c=1; echo "（退出码 ${c}）"; exit "$c" ;;
      *) echo "$r"; exit 1 ;;
    esac ;;
  translate-in) YADE_TASK="${YADE_RECEPTION:-${YADE_TASK:-}}" call translate-in --data-urlencode "text@-" ;;
  progress) [ -n "$2" ] || { echo '用法：ade progress "<这一阶段做成了什么>"'; exit 1; }
    call progress --data-urlencode "text=$2" ;;
  call) shift; by=; model=; effort=; tmo=300; pf=; stdin=; pos=()
    while [ $# -gt 0 ]; do case "$1" in --by) by=$2; shift 2 ;; --model) model=$2; shift 2 ;; --effort) effort=$2; shift 2 ;; --timeout) tmo=$2; shift 2 ;; --prompt-file) pf=$2; shift 2 ;; -) stdin=1; shift ;; *) pos+=("$1"); shift ;; esac; done
    use='用法：ade call --by claude|codex|gemini "<问题>" [--prompt-file <文件>] [--model <型号>] [--effort <档位>] [--timeout <秒>] [-]（写 - 就再从标准输入读长内容）'
    [ "${ADE_CALL_DEPTH:-0}" -ge 1 ] && { echo "ade call 里面不能再 ade call"; exit 1; }
    case "$by" in claude|codex|gemini|agy) ;; *) echo "$use"; exit 1 ;; esac
    [[ "$model$effort" =~ ^[A-Za-z0-9._:-]*$ ]] || { echo "型号 / 档位里有不认识的字符"; exit 1; }
    [[ "$tmo" =~ ^[0-9]+$ ]] && [ "$tmo" -ge 10 ] || { echo "--timeout 要写秒数（至少 10）"; exit 1; }
    q="${pos[*]}"
    if [ -n "$pf" ]; then [ -r "$pf" ] || { echo "读不到 $pf"; exit 1; }; q="$q"$'\n\n'"$(cat "$pf")"; fi
    # 只在写了 - 时读标准输入：从工具里调时标准输入可能一直开着，自己去读会卡住
    [ -n "$stdin" ] && q="$q"$'\n\n'"$(cat)"
    [ -n "${q//[[:space:]]/}" ] || { echo "$use"; exit 1; }
    d="$HOME/.yolo/ade/calls"; mkdir -p "$d"; id="$(date +%Y%m%d-%H%M%S)-$$-$by"; out="$d/$id.md"
    printf '%s\n\n%s\n' "This is a read-only consultation from another agent working in $PWD. Don't edit files or run commands that change anything. Put the conclusion first and keep the answer short; detail only where it matters." "$q" > "$d/$id.prompt"
    case "$by" in
      claude) cmd=(claude -p --no-session-persistence --permission-mode plan); [ -n "$model" ] && cmd+=(--model "$model"); [ -n "$effort" ] && cmd+=(--effort "$effort") ;;
      codex) cmd=(codex exec --ephemeral -s read-only --skip-git-repo-check -o "$out"); [ -n "$model" ] && cmd+=(-m "$model"); [ -n "$effort" ] && cmd+=(-c "model_reasoning_effort=$effort") ;;
      *) cmd=(agy --mode plan --print-timeout "${tmo}s"); [ -n "$model" ] && cmd+=(--model "$model"); [ -n "$effort" ] && cmd+=(--effort "$effort"); cmd+=(-p "$(cat "$d/$id.prompt")") ;;
    esac
    start=$SECONDS
    # 单独一个进程组：超时、或者调它的命令被打断时整组关掉，不留下还在花钱的进程
    set -m
    if [ "$by" = codex ]; then ADE_CALL_DEPTH=1 "${cmd[@]}" < "$d/$id.prompt" > "$d/$id.log" 2>&1 &
    else ADE_CALL_DEPTH=1 "${cmd[@]}" < "$d/$id.prompt" > "$out" 2> "$d/$id.log" & fi
    pid=$!
    set +m
    trap 'kill -TERM -$pid 2>/dev/null; exit 130' INT TERM HUP
    ( sleep "$tmo"; kill -TERM -"$pid" 2>/dev/null; sleep 5; kill -KILL -"$pid" 2>/dev/null ) >/dev/null 2>&1 & wd=$!
    wait "$pid"; rc=$?
    { kill "$wd"; wait "$wd"; } 2>/dev/null; trap - INT TERM HUP
    secs=$((SECONDS - start))
    if [ "$rc" -ne 0 ] && [ "$secs" -ge "$tmo" ]; then echo "【没跑完：${tmo} 秒到了，已经停掉。下面是已有的输出】"
    elif [ "$rc" -ne 0 ]; then echo "【出错了（退出码 $rc），错误信息在 $d/$id.log】"; tail -5 "$d/$id.log"; fi
    [ -s "$out" ] || { echo "（没有输出）"; exit 1; }
    echo "ade call --by $by 用了 ${secs} 秒；全文：$out"
    echo
    # 只打印开头 6000 字（结论在前），全文在文件里，要细节再去读
    python3 -I -c 'import sys; t=open(sys.argv[1], encoding="utf-8", errors="replace").read(); print(t[:6000] + ("\n\n……（后面还有 %d 字，看全文：%s）" % (len(t) - 6000, sys.argv[1]) if len(t) > 6000 else ""))' "$out" ;;
  *) cat <<'H'
主 agent 用：
ade roles                         有哪些角色、各用什么模型
ade dispatch <角色> "<要做的事>" "<短标题>" [--model <型号>] [--effort <档位>]
                                  开一个子任务交给这个角色（短标题 15 字内；简单的活可以用低一档的型号）
ade models                        子任务能用哪些型号、档位
ade call --by claude|codex|gemini "<问题>" [--prompt-file <文件>] [--timeout <秒>] [-]
                                  让另一家模型只读地看一次、给结论（新上下文；全文存在 ~/.yolo/ade/calls/）
ade review [<编号>] ["<重点>"] [--prompt-file <文件>] [--by claude|codex|gemini] [--model <型号>] [--effort <档位>]
                                  让另一个模型交叉评审这个人（不写编号就是审主任务自己）的产出；
                                  用户点名让哪个模型审就加 --by，不写按用户在 ADE 里选的
ade tasks                         派出去的子任务和状态
ade read <编号> [行数]             看某个子任务最近说了什么
ade send <编号> "<话>"             让子任务返工、补充说明、回答它的问题
ade decided <编号> "<选项>"         接待在问用户的事，用户在你这里答了：交回去，卡片一起收、对方会收到；用户以前定过的加 --said "<原话>"。接待交给你办的事，办完把发给对方的原话写在这里；要等别人才能接着办的，写 --wait "<在等什么>"
子任务用：
ade done "<做了什么、怎么验证的>"   做完交回，主 agent 会验收
ade ask "<问题>"                   卡住了问主 agent
ade progress "<阶段成果>"          报一下这一阶段做成了什么（不用停下）
都能用：
ade ui                            回复里能用的组件（选择、表单、图表、流程图……）怎么写
ade secret "<为什么要输、输哪个密码>" '<命令>'
                                  命令里要用户输密码、验证码时用：用户在 ADE（电脑、手机都行）里看到命令、输好了才跑，输出回给你，你看不到密码
ade msg <人> "<话>"                 本机装了消息桥时，替你发一条消息给某人，发到群里写 ade msg --group <群名> "<话>"（只发，不等回复；这个任务开着接待时，对方回的会分回来）。话用第一人称「我」写，不写你的名字，也不写「某某让我转告」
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

    /// ade 脚本语法对，ade call 的护栏都在：不能套娃、只读、不存会话、整组关掉
    #[test]
    fn ade_script_is_valid_and_call_is_guarded() {
        let dir = std::env::temp_dir().join(format!("yade-ade-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("ade");
        std::fs::write(&f, ADE).unwrap();
        let ok = std::process::Command::new("bash").arg("-n").arg(&f).status().unwrap();
        assert!(ok.success());
        for want in ["ADE_CALL_DEPTH", "--permission-mode plan", "--no-session-persistence", "--ephemeral -s read-only", "--mode plan", "kill -TERM -\"$pid\"", "tmo=300", "secret-wait"] {
            assert!(ADE.contains(want), "{want}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
