//! yade：YOLO ADE 命令行。也负责跑 daemon（`yade daemon run`）。
use anyhow::{bail, Result};
use serde_json::{json, Value};
use yade_core::{client, daemon, feishu::status_cn, paths};

const HELP: &str = "YOLO ADE 命令行

  yade review [--no-wait]               审当前目录未提交的改动（只读，不改代码）
  yade run \"需求\" [--solo] [--takeover] [--author 研发] [--reviewer 测试] [--rounds 2] [--criteria \"…\"]...
                                        写+审（默认）：在独立 worktree 里写，另一个成员只读审
  yade ls [--mine]                      任务列表（--mine：只看需要我处理的）
  yade show <id> | logs <id> [--run R] | diff <id> | wait <id>
  yade stop <id> | retry <id> | discard <id> | accept <id> [--merge]
  yade inbox                            需要我处理：待拍板 / 失败 / 状态未知
  yade decide <决策ID> <答案>           例如 yade decide 3 采纳审者
  yade project add [路径] [--name N] [--validate \"cargo test\"]... | project ls | project set <id> --validate \"…\"
  yade member ls [--project ID] | member add --role art [--name 美术2] [--runner codex] [--project ID]
  yade member set <id> [--runner R] [--name N] [--reviewer 成员ID]
  yade runner ls | runner probe [id]
  yade runner add-http <id> --base-url URL --model M [--key env:VAR] [--data-flow local|external]
  yade runner add-cli <id> --bin B --author-cmd \"…\" --review-cmd \"…\"
  yade feishu ingest [--json '<消息 JSON>']  飞书消息按固定规则处理（不传 --json 则读 stdin）
  yade feishu outbox [--mark-sent ID]   待发到飞书的通知 / 请示
  yade daemon run|start|stop|status|install|uninstall
";

fn main() {
    // 输出接到 head / grep -q 时，管道提前关闭不应 panic
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL); }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = real_main(args) {
        eprintln!("错误：{e}");
        std::process::exit(1);
    }
}

struct Args { pos: Vec<String>, flags: Vec<(String, Option<String>)> }
impl Args {
    fn parse(v: &[String], bool_flags: &[&str]) -> Args {
        let mut pos = vec![]; let mut flags = vec![]; let mut it = v.iter().peekable();
        while let Some(a) = it.next() {
            if let Some(k) = a.strip_prefix("--") {
                if bool_flags.contains(&k) { flags.push((k.to_string(), None)); }
                else { flags.push((k.to_string(), it.next().cloned())); }
            } else { pos.push(a.clone()); }
        }
        Args { pos, flags }
    }
    fn get(&self, k: &str) -> Option<String> { self.flags.iter().rev().find(|(x, _)| x == k).and_then(|(_, v)| v.clone()) }
    fn all(&self, k: &str) -> Vec<String> { self.flags.iter().filter(|(x, _)| x == k).filter_map(|(_, v)| v.clone()).collect() }
    fn has(&self, k: &str) -> bool { self.flags.iter().any(|(x, _)| x == k) }
}

fn call(m: &str, p: Value) -> Result<Value> {
    let exe = std::env::current_exe()?;
    client::ensure_daemon(&exe)?;
    client::call(m, p)
}

fn id_arg(a: &Args, n: usize) -> Result<i64> {
    a.pos.get(n).and_then(|x| x.trim_start_matches('#').parse().ok()).ok_or_else(|| anyhow::anyhow!("缺少任务编号"))
}
fn sv(v: &Value, k: &str) -> String { v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string() }
fn iv(v: &Value, k: &str) -> i64 { v.get(k).and_then(|x| x.as_i64()).unwrap_or(0) }

fn real_main(args: Vec<String>) -> Result<()> {
    let Some(cmd) = args.first().cloned() else { print!("{HELP}"); return Ok(()) };
    let rest = &args[1..];
    let cwd = std::env::current_dir()?.to_string_lossy().to_string();
    match cmd.as_str() {
        "-h" | "--help" | "help" => print!("{HELP}"),
        "-V" | "--version" => println!("yade {}", env!("CARGO_PKG_VERSION")),
        "daemon" => return daemon_cmd(rest),
        // 调试用：直接调 daemon 接口，yade rpc task.show '{"id":1}'
        "rpc" => {
            let m = rest.first().cloned().ok_or_else(|| anyhow::anyhow!("用法：yade rpc <method> [json]"))?;
            let p: Value = match rest.get(1) { Some(j) => serde_json::from_str(j)?, None => json!({}) };
            println!("{}", call(&m, p)?);
        }
        "review" => {
            let a = Args::parse(rest, &["no-wait"]);
            let path = a.pos.first().cloned().unwrap_or(cwd);
            let t = call("task.create", json!({"path": path, "formation": "review_only",
                "goal": a.get("goal").unwrap_or_else(|| "审查当前未提交的改动：找出会导致崩溃、数据错误、安全问题或需求失效的真实问题".into()),
                "reviewer_name": a.get("reviewer")}))?;
            println!("已建任务 #{}（只审）", iv(&t, "id"));
            if !a.has("no-wait") { wait(iv(&t, "id"))?; }
        }
        "run" => {
            let a = Args::parse(rest, &["solo", "takeover", "no-wait", "wait"]);
            let goal = a.pos.join(" ");
            if goal.trim().is_empty() { bail!("要写需求：yade run \"…\""); }
            let t = call("task.create", json!({"path": a.get("path").unwrap_or(cwd), "goal": goal,
                "formation": if a.has("solo") { "solo" } else { "write_review" }, "takeover": a.has("takeover"),
                "author_name": a.get("author"), "reviewer_name": a.get("reviewer"),
                "max_rounds": a.get("rounds").and_then(|x| x.parse::<i64>().ok()), "criteria": a.all("criteria"), "title": a.get("title")}))?;
            println!("已建任务 #{}：{}", iv(&t, "id"), sv(&t, "title"));
            if a.has("wait") { wait(iv(&t, "id"))?; }
        }
        "ls" => {
            let a = Args::parse(rest, &["mine"]);
            let ts = call("task.list", json!({"mine": a.has("mine")}))?;
            for t in ts.as_array().unwrap() { print_task_line(t); }
            if ts.as_array().unwrap().is_empty() { println!("（没有任务）"); }
        }
        "inbox" => {
            let ts = call("inbox", json!({}))?;
            if ts.as_array().unwrap().is_empty() { println!("没有需要你处理的事"); }
            for t in ts.as_array().unwrap() {
                print_task_line(t);
                for d in t["decisions"].as_array().unwrap() {
                    println!("    决策 {}：{}  选项：{}", iv(d, "id"), sv(d, "question"), sv(d, "options"));
                }
            }
        }
        "show" => { let id = id_arg(&Args::parse(rest, &[]), 0)?; print_task(&call("task.show", json!({"id": id}))?); }
        "wait" => wait(id_arg(&Args::parse(rest, &[]), 0)?)?,
        "logs" => {
            let a = Args::parse(rest, &[]);
            let r = call("task.log", json!({"id": id_arg(&a, 0)?, "run_id": a.get("run").and_then(|x| x.parse::<i64>().ok())}))?;
            println!("── run #{} {} [{}] ──\n{}", iv(&r, "run_id"), sv(&r, "role"), sv(&r, "status"), sv(&r, "text"));
        }
        "diff" => { let r = call("task.diff", json!({"id": id_arg(&Args::parse(rest, &[]), 0)?}))?; println!("{}", sv(&r, "text")); }
        "stop" => { call("task.stop", json!({"id": id_arg(&Args::parse(rest, &[]), 0)?}))?; println!("已停止"); }
        "retry" => { call("task.retry", json!({"id": id_arg(&Args::parse(rest, &[]), 0)?}))?; println!("已重跑当前步骤"); }
        "discard" => { call("task.discard", json!({"id": id_arg(&Args::parse(rest, &[]), 0)?}))?; println!("已丢弃"); }
        "accept" => {
            let a = Args::parse(rest, &["merge"]);
            let r = call("task.accept", json!({"id": id_arg(&a, 0)?, "mode": if a.has("merge") { "merge" } else { "branch" }}))?;
            println!("{}", sv(&r, "text"));
        }
        "decide" => {
            let a = Args::parse(rest, &[]);
            let did: i64 = a.pos.first().and_then(|x| x.parse().ok()).ok_or_else(|| anyhow::anyhow!("缺少决策 ID"))?;
            let ans = a.pos.get(1).cloned().ok_or_else(|| anyhow::anyhow!("缺少答案"))?;
            println!("{}", sv(&call("decision.answer", json!({"decision_id": did, "answer": ans, "by": "主人（命令行）"}))?, "text"));
        }
        "project" => {
            let a = Args::parse(&rest[1.min(rest.len())..], &[]);
            match rest.first().map(|s| s.as_str()) {
                Some("add") => {
                    let path = a.pos.first().cloned().unwrap_or(cwd);
                    let p = call("project.add", json!({"path": path, "name": a.get("name"), "validate": a.all("validate")}))?;
                    println!("项目 {}：{}（{}）", iv(&p, "id"), sv(&p, "name"), sv(&p, "path"));
                }
                Some("set") => {
                    let mut p = json!({"id": id_arg(&a, 0)?});
                    if a.has("validate") { p["validate"] = json!(a.all("validate")); }
                    if let Some(x) = a.get("rules") { p["rules"] = json!(x); }
                    if let Some(x) = a.get("base-branch") { p["base_branch"] = json!(x); }
                    let r = call("project.update", p)?;
                    println!("已更新：验证命令 {}", sv(&r, "validate_cmds"));
                }
                _ => for p in call("project.list", json!({}))?.as_array().unwrap() {
                    println!("{:>3}  {}  {}  验证：{}  进行中 {} · 待我处理 {}", iv(p, "id"), sv(p, "name"), sv(p, "path"), sv(p, "validate_cmds"), iv(p, "active"), iv(p, "needs_me"));
                },
            }
        }
        "member" => {
            let a = Args::parse(&rest[1.min(rest.len())..], &[]);
            let pid = match a.get("project").and_then(|x| x.parse::<i64>().ok()) {
                Some(x) => x,
                None => project_for_cwd(&cwd)?,
            };
            match rest.first().map(|s| s.as_str()) {
                Some("add") => {
                    let m = call("member.save", json!({"project_id": pid, "role": a.get("role").unwrap_or("dev".into()), "name": a.get("name"), "runner_id": a.get("runner").unwrap_or_default()}))?;
                    println!("成员 {}：{}（{}）", iv(&m, "id"), sv(&m, "name"), sv(&m, "runner_id"));
                }
                Some("set") => {
                    let id = id_arg(&a, 0)?;
                    let cur = call("member.list", json!({"project_id": pid}))?.as_array().unwrap().iter().find(|m| iv(m, "id") == id).cloned()
                        .ok_or_else(|| anyhow::anyhow!("这个项目里没有成员 {id}（用 --project 指定项目）"))?;
                    let m = call("member.save", json!({"id": id, "project_id": pid, "role": sv(&cur, "role"),
                        "name": a.get("name").unwrap_or(sv(&cur, "name")), "runner_id": a.get("runner").unwrap_or(sv(&cur, "runner_id")),
                        "rules": sv(&cur, "rules"), "can_write": iv(&cur, "can_write") == 1,
                        "write_scope": serde_json::from_str::<Value>(&sv(&cur, "write_scope")).unwrap_or(json!([])),
                        "reviewer_member_id": a.get("reviewer").and_then(|x| x.parse::<i64>().ok()).or(cur.get("reviewer_member_id").and_then(|x| x.as_i64()))}))?;
                    println!("已更新成员 {}：{}（{}）", iv(&m, "id"), sv(&m, "name"), sv(&m, "runner_id"));
                }
                _ => for m in call("member.list", json!({"project_id": pid}))?.as_array().unwrap() {
                    let busy = if m["busy"].is_null() { "空闲".to_string() } else { format!("忙：#{} {}", iv(&m["busy"], "id"), sv(&m["busy"], "status_note")) };
                    println!("{:>3}  {:<4} {:<6} 执行端 {:<14} {}", iv(m, "id"), sv(m, "name"), sv(m, "role"), sv(m, "runner_id"), busy);
                },
            }
        }
        "runner" => {
            let a = Args::parse(&rest[1.min(rest.len())..], &[]);
            match rest.first().map(|s| s.as_str()) {
                Some("probe") => for r in call("runner.probe", json!({"id": a.pos.first().cloned().unwrap_or_default()}))?.as_array().unwrap() {
                    let p = &r["probe"];
                    println!("{:<14} {} {}{}", sv(r, "id"), if p["ok"].as_bool() == Some(true) { "✓" } else { "✗" }, sv(p, "version"), sv(p, "detail"));
                },
                Some("add-http") => {
                    let id = a.pos.first().cloned().ok_or_else(|| anyhow::anyhow!("缺少 id"))?;
                    let r = call("runner.save", json!({"id": id, "config": {"kind": "http", "format": "openai",
                        "base_url": a.get("base-url").unwrap_or_default(), "model": a.get("model").unwrap_or_default(),
                        "key": a.get("key").unwrap_or_default(), "data_flow": a.get("data-flow").unwrap_or("unknown".into())}}))?;
                    println!("已保存执行端 {}", sv(&r, "id"));
                }
                Some("add-cli") => {
                    let id = a.pos.first().cloned().ok_or_else(|| anyhow::anyhow!("缺少 id"))?;
                    let r = call("runner.save", json!({"id": id, "config": {"kind": "cli", "bin": a.get("bin").unwrap_or_default(),
                        "author_cmd": a.get("author-cmd").unwrap_or_default(), "review_cmd": a.get("review-cmd").unwrap_or_default(),
                        "pre": a.get("pre").unwrap_or_default(), "data_flow": a.get("data-flow").unwrap_or("unknown".into())}}))?;
                    println!("已保存执行端 {}", sv(&r, "id"));
                }
                _ => for r in call("runner.list", json!({}))?.as_array().unwrap() {
                    let p: Value = serde_json::from_str(&sv(r, "probe")).unwrap_or(Value::Null);
                    let st = if p.is_null() { "未探测".to_string() } else if p["ok"].as_bool() == Some(true) { format!("✓ {}", sv(&p, "version")) } else { format!("✗ {}", sv(&p, "detail")) };
                    println!("{:<14} {:<5} 数据流 {:<9} {}", sv(r, "id"), sv(r, "kind"), sv(r, "data_flow"), st);
                },
            }
        }
        "feishu" => {
            let a = Args::parse(&rest[1.min(rest.len())..], &[]);
            match rest.first().map(|s| s.as_str()) {
                Some("ingest") => {
                    let raw = match a.get("json") { Some(j) => j, None => { let mut s = String::new(); std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?; s } };
                    let msg: Value = serde_json::from_str(raw.trim())?;
                    println!("{}", call("feishu.ingest", msg)?);
                }
                Some("outbox") => {
                    if let Some(id) = a.get("mark-sent") { call("outbox.mark_sent", json!({"id": id.parse::<i64>()?}))?; println!("ok"); }
                    else { println!("{}", serde_json::to_string_pretty(&call("outbox.pending", json!({}))?)?); }
                }
                _ => bail!("用法：yade feishu ingest|outbox"),
            }
        }
        _ => { eprint!("{HELP}"); bail!("未知命令 {cmd}"); }
    }
    Ok(())
}

fn project_for_cwd(cwd: &str) -> Result<i64> {
    let ps = call("project.list", json!({}))?;
    let arr = ps.as_array().unwrap();
    if let Some(p) = arr.iter().filter(|p| cwd.starts_with(&sv(p, "path"))).max_by_key(|p| sv(p, "path").len()) { return Ok(iv(p, "id")); }
    arr.last().map(|p| iv(p, "id")).ok_or_else(|| anyhow::anyhow!("还没有项目：yade project add <路径>"))
}

fn print_task_line(t: &Value) {
    let mark = match sv(t, "status").as_str() { "needs_decision" | "failed" | "unknown" => "●", "running" | "queued" => "◐", "ready" | "reviewed" => "✓", _ => "○" };
    let who = match (t.get("author"), t.get("reviewer")) {
        (Some(a), Some(r)) => format!("{}→{}", sv(a, "name"), sv(r, "name")),
        (Some(a), None) => sv(a, "name"),
        (None, Some(r)) => format!("审：{}", sv(r, "name")),
        _ => String::new(),
    };
    println!("{mark} #{:<4} {:<22} {:<10} 第{}轮 {}  {}", iv(t, "id"), sv(t, "title"), who, iv(t, "round"), status_cn(&sv(t, "status")), sv(t, "status_note"));
}

fn print_task(t: &Value) {
    println!("#{} {}  [{}] {}", iv(t, "id"), sv(t, "title"), status_cn(&sv(t, "status")), sv(t, "status_note"));
    println!("阵型 {} · 第 {}/{} 轮 · PASS {}", sv(t, "formation"), iv(t, "round"), iv(t, "max_rounds"), if iv(t, "pass") == 1 { "是" } else { "否" });
    if !sv(t, "branch").is_empty() { println!("分支 {} · worktree {}", sv(t, "branch"), sv(t, "worktree")); }
    println!("需求：{}", sv(t, "goal"));
    let fs = t["findings"].as_array().unwrap();
    if !fs.is_empty() {
        println!("\n问题账本：");
        for f in fs {
            println!("  F{:<3} {:<8} {:<13} {}:{}  {}", iv(f, "seq"), sv(f, "severity"), sv(f, "status"), sv(f, "file"), iv(f, "line"), sv(f, "claim"));
        }
    }
    for d in t["decisions"].as_array().unwrap() {
        println!("\n待你决定（决策 {}）：{}\n  yade decide {} <{}>", iv(d, "id"), sv(d, "question"), iv(d, "id"), sv(d, "options"));
    }
    println!("\n过程：");
    for e in t["events"].as_array().unwrap() { println!("  · {}", sv(e, "text")); }
}

fn wait(id: i64) -> Result<()> {
    let mut last = String::new();
    loop {
        let t = call("task.show", json!({"id": id}))?;
        let note = format!("{} {}", status_cn(&sv(&t, "status")), sv(&t, "status_note"));
        if note != last { eprintln!("· {note}"); last = note; }
        if !["queued", "running"].contains(&sv(&t, "status").as_str()) { print_task(&t); return Ok(()); }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

fn daemon_cmd(rest: &[String]) -> Result<()> {
    let exe = std::env::current_exe()?;
    match rest.first().map(|s| s.as_str()).unwrap_or("status") {
        "run" => daemon::run()?,
        "start" => { client::ensure_daemon(&exe)?; println!("daemon 在运行"); }
        "status" => match client::call("ping", json!({})) {
            Ok(v) => println!("运行中 pid={} 版本 {}  数据目录 {}", iv(&v, "pid"), sv(&v, "version"), paths::home().display()),
            Err(_) => println!("没在运行"),
        },
        "stop" => {
            match client::call("ping", json!({})) {
                Ok(v) => { unsafe { libc::kill(iv(&v, "pid") as i32, libc::SIGTERM); } println!("已停止 daemon（正在跑的任务子进程不受影响，下次启动后接着跟踪）"); }
                Err(_) => println!("没在运行"),
            }
        }
        "install" => {
            let home = std::env::var("HOME")?;
            let plist = format!("{home}/Library/LaunchAgents/com.yolo.yade.plist");
            let body = format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>com.yolo.yade</string>
  <key>ProgramArguments</key><array><string>{}</string><string>daemon</string><string>run</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict></plist>
"#, exe.display(), paths::log_path().display(), paths::log_path().display());
            std::fs::write(&plist, body)?;
            let uid = std::process::Command::new("id").arg("-u").output()?;
            let uid = String::from_utf8_lossy(&uid.stdout).trim().to_string();
            let _ = std::process::Command::new("launchctl").args(["bootout", &format!("gui/{uid}"), &plist]).output();
            let st = std::process::Command::new("launchctl").args(["bootstrap", &format!("gui/{uid}"), &plist]).status()?;
            println!("{}：{plist}", if st.success() { "已安装开机常驻" } else { "写好了 plist，但 launchctl 加载失败" });
        }
        "uninstall" => {
            let home = std::env::var("HOME")?;
            let plist = format!("{home}/Library/LaunchAgents/com.yolo.yade.plist");
            let uid = String::from_utf8_lossy(&std::process::Command::new("id").arg("-u").output()?.stdout).trim().to_string();
            let _ = std::process::Command::new("launchctl").args(["bootout", &format!("gui/{uid}"), &plist]).output();
            let _ = std::fs::remove_file(&plist);
            println!("已移除常驻");
        }
        x => bail!("未知 daemon 子命令 {x}"),
    }
    Ok(())
}

