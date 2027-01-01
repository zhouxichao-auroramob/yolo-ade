//! 本机模型一键导入：看每个 CLI 在用户的登录 shell 里是怎么启动的、走什么代理。
//! ADE 启动模型时也是在登录 shell 里按名字调用，.zshrc 里的函数、代理、前置检查都和终端里一模一样，
//! 所以这里只做「看清楚、显示出来」，不保存任何代理地址和账号。

use std::collections::HashMap;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{home, tilde};

/// 支持的模型 CLI：(命令, 显示名, 带初始问题的方式)
pub const CLIS: &[(&str, &str, Prompt)] = &[
    ("claude", "Claude Code", Prompt::Arg),
    ("codex", "Codex", Prompt::Arg),
    ("agy", "Gemini（Antigravity）", Prompt::Flag("-i")),
    ("gemini", "Gemini CLI", Prompt::Flag("-i")),
    ("kimi", "Kimi", Prompt::Type),
    ("cursor-agent", "Cursor Agent", Prompt::Arg),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prompt {
    /// 直接跟在命令后面
    Arg,
    /// 用这个参数带上
    Flag(&'static str),
    /// 不支持带着启动，启动后在终端里输入
    Type,
}

/// 每个模型要连的服务，测通不通就访问它
pub fn endpoint(cli: &str) -> &'static str {
    match cli {
        "claude" => "https://api.anthropic.com",
        "codex" => "https://chatgpt.com",
        "agy" | "gemini" => "https://generativelanguage.googleapis.com",
        "kimi" => "https://api.kimi.com",
        "cursor-agent" => "https://api2.cursor.sh",
        _ => "https://www.google.com",
    }
}

/// 经代理（没有就直连）请求一次，回了任何 HTTP 状态码都算通
fn reach(url: &str, proxy: Option<&str>) -> bool {
    let mut cmd = Command::new("curl");
    cmd.args(["-s", "-o", "/dev/null", "-m", "8", "-w", "%{http_code}"]);
    match proxy {
        Some(p) => cmd.args(["--proxy", p]),
        None => cmd.args(["--noproxy", "*"]),
    };
    cmd.arg(url)
        .stdin(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_start_matches('0').len() > 0)
        .unwrap_or(false)
}

/// Claude 自己设了中转地址时测中转
fn claude_base_url() -> Option<String> {
    let text = std::fs::read_to_string(home().join(".claude/settings.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get("env")?.get("ANTHROPIC_BASE_URL")?.as_str().map(str::to_string).filter(|s| s.starts_with("http"))
}

pub fn prompt_mode(cli: &str) -> Prompt {
    CLIS.iter().find(|c| c.0 == cli).map_or(Prompt::Type, |c| c.2)
}

pub fn display_name(cli: &str) -> String {
    CLIS.iter().find(|c| c.0 == cli).map_or_else(|| cli.to_string(), |c| c.1.to_string())
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct LocalModel {
    pub id: String,
    pub name: String,
    /// command / function / alias / none
    pub kind: String,
    /// 程序本体位置
    pub path: Option<String>,
    pub version: Option<String>,
    /// 一句话说明怎么启动的，如「.zshrc 里的函数」
    pub launch: String,
    /// 代理，只显示主机和端口，账号密码去掉
    pub proxy: Option<String>,
    /// 代理从哪来，如「~/.codex/proxy.env」
    pub proxy_from: Option<String>,
    /// 代理现在连不连得上
    pub proxy_ok: Option<bool>,
    /// 真去它的服务地址发一次请求：通了 true，不通 false
    #[serde(default)]
    pub reach_ok: Option<bool>,
    /// 测的哪个地址
    #[serde(default)]
    pub endpoint: Option<String>,
    /// 启动前会先跑的检查脚本
    pub precheck: Option<String>,
    /// 在哪台远程机器上；本机为空
    #[serde(default)]
    pub host: Option<String>,
    /// 真发一句话试过：回得上来 true，回不上来 false；没试过为空
    #[serde(default)]
    pub works: Option<bool>,
    /// 实际回话的模型（能看出来时），如 claude-sonnet-5-5、gpt-5.6-sol
    #[serde(default)]
    pub actual_model: Option<String>,
    /// 用不了的原因，一句话
    #[serde(default)]
    pub fail: Option<String>,
    /// 能选的具体型号（如 Opus 5.5、gpt-6.3-astra），各自支持哪些推理档位
    #[serde(default)]
    pub variants: Vec<Variant>,
    /// 这台机器上默认用哪个型号、哪个档位（CLI 自己配置里写的）
    #[serde(default)]
    pub default_variant: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
}

/// 一个具体型号
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Variant {
    pub id: String,
    pub name: String,
    /// 支持的推理档位（low / medium / high / xhigh / max…），空表示不分档
    #[serde(default)]
    pub efforts: Vec<String>,
    /// 检测时用这个型号也发了一句：回得上来 true，回不上来 false（比如套餐里没有、已经下线）；没试过为空
    #[serde(default)]
    pub works: Option<bool>,
    /// 用不了的原因
    #[serde(default)]
    pub fail: Option<String>,
}

/// 读不到 Claude Code 的型号表时用这几档
const CLAUDE_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
const AGY_EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];
/// 见过的所有档位，从低到高：认型号名后面带的档位、排先后用
const ALL_EFFORTS: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];

/// Claude Code 缓存的型号表里，每个型号各有哪几档（型号写法可能带日期：claude-haiku-4-5-20251001）
fn claude_efforts(catalog: &str) -> Vec<(String, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(catalog.trim()).unwrap_or_default();
    let list = v.pointer("/catalog/config/models").and_then(|m| m.as_array()).cloned().unwrap_or_default();
    list.iter()
        .filter_map(|m| {
            let t = m.get("thinking")?;
            let levels: Vec<String> = t.get("effort_options").and_then(|l| l.as_array()).map(|l| l.iter().filter_map(|e| e.get("id")?.as_str()).filter(|e| safe_arg(e)).map(str::to_string).collect()).unwrap_or_default();
            // 写着分档却没读到档位：格式变了，当没读到
            if levels.is_empty() && t.get("type").and_then(|x| x.as_str()) != Some("none") {
                return None;
            }
            Some((m.get("id")?.as_str()?.to_string(), levels))
        })
        .collect()
}

/// 型号、档位只认这些字符，可以直接拼进命令行（本机、远程都一样，不用再转义）
pub fn safe_arg(s: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-/:[]".contains(c))
}

/// 选了型号、档位时加在命令后面的参数；没选的那项就用 CLI 自己的默认
pub fn spec_flags(cli: &str, model: Option<&str>, effort: Option<&str>) -> String {
    let model = model.filter(|m| safe_arg(m));
    let effort = effort.filter(|e| safe_arg(e));
    let mut f = String::new();
    if let Some(m) = model {
        f += &match cli {
            "codex" | "kimi" | "gemini" => format!(" -m {m}"),
            _ => format!(" --model {m}"),
        };
    }
    if let Some(e) = effort {
        f += &match cli {
            "claude" | "agy" => format!(" --effort {e}"),
            "codex" => format!(" -c model_reasoning_effort={e}"),
            _ => String::new(),
        };
    }
    f
}

/// 各 CLI 读型号列表的命令（在登录 shell 里跑，本机远程一样）
fn variants_command(cli: &str) -> Option<&'static str> {
    Some(match cli {
        // 设置里的默认型号 + 装着的 Claude Code 自带的型号表（升级 Claude Code，这里跟着有新型号）
        "claude" => "cat ~/.claude/settings.json 2>/dev/null; print -r -- @@MODELS; B=$(command -v claude); grep -aoE \"claude-(opus|sonnet|haiku|fable)-[0-9]+(-[0-9]+)?\" \"$(readlink -f \"$B\" 2>/dev/null || echo \"$B\")\" 2>/dev/null | sort -u; print -r -- @@CATALOG; C=~/.claude/cache/model-catalog; F=$(ls -t $C 2>/dev/null | grep -e \"-cc[.]json$\" | head -1); [ -n \"$F\" ] && cat \"$C/$F\"",
        "codex" => "cat ~/.codex/models_cache.json 2>/dev/null; print -r -- @@CONFIG; grep -E '^(model|model_reasoning_effort) *=' ~/.codex/config.toml 2>/dev/null",
        "agy" => "agy models 2>&1 | head -60",
        // 配置里登记的 + 官方现在给这个账号的（用配置里自己的密钥去问；密钥走标准输入，不出现在进程列表里）
        "kimi" => r#"C=~/.kimi-code/config.toml; cat $C 2>/dev/null; P=$(awk -F'"' '/^\[/{k=u="";p=/^\[providers\./} p&&/^api_key *=/{k=$2} p&&/^base_url *=/{u=$2} p&&k!=""&&u~/^https:\/\/api\.kimi\.com\//{print u" "k;exit}' $C 2>/dev/null); [ -n "$P" ] && { print -r -- @@LIVE; print -r -- "header = \"Authorization: Bearer ${P#* }\"" | curl -sf -m 8 -K - "${P%% *}/models"; }"#,
        "cursor-agent" => "cursor-agent models 2>&1 | head -80",
        _ => return None,
    })
}

/// claude-fable-5-1 → ("fable", (5, 1))；带日期的老写法不算
fn claude_version(id: &str) -> Option<(&'static str, (u32, u32))> {
    let rest = id.strip_prefix("claude-")?;
    let family = ["opus", "sonnet", "haiku", "fable"].into_iter().find(|f| rest.starts_with(&format!("{f}-")))?;
    let mut nums = rest[family.len() + 1..].split('-').map(|n| n.parse::<u32>().ok());
    let major = nums.next()??;
    let minor = match nums.next() {
        Some(Some(n)) if n < 100 => n,
        Some(_) => return None,
        None => 0,
    };
    Some((family, (major, minor)))
}

fn titled(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// claude-fable-5-2 → Fable 5.2；claude-opus-5 → Opus 5
pub fn claude_name(id: &str) -> String {
    match claude_version(id) {
        Some((f, (a, 0))) if !id.ends_with("-0") => format!("{} {a}", titled(f)),
        Some((f, (a, b))) => format!("{} {a}.{b}", titled(f)),
        None => id.to_string(),
    }
}

/// 从命令输出里读出型号、默认型号、默认档位
pub fn parse_variants(cli: &str, out: &str) -> (Vec<Variant>, Option<String>, Option<String>) {
    let efforts = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match cli {
        "claude" => {
            let (out, catalog) = out.split_once("@@CATALOG").unwrap_or((out, ""));
            let (settings, ids) = out.split_once("@@MODELS").unwrap_or((out, ""));
            let table = claude_efforts(catalog);
            let levels = |id: &str| table.iter().find(|(m, _)| m == id || m.strip_prefix(id).is_some_and(|r| r.len() == 9 && r.starts_with('-'))).map_or_else(|| efforts(CLAUDE_EFFORTS), |(_, l)| l.clone());
            // 每个系列取版本最新的一个：claude-fable-5-1 → Fable 5.1
            let mut latest: Vec<(&str, (u32, u32), String)> = vec![];
            for id in ids.split_whitespace() {
                let Some((family, ver)) = claude_version(id) else { continue };
                match latest.iter_mut().find(|(f, _, _)| *f == family) {
                    Some(l) if l.1 < ver => *l = (family, ver, id.to_string()),
                    Some(_) => {}
                    None => latest.push((family, ver, id.to_string())),
                }
            }
            let order = ["opus", "sonnet", "haiku", "fable"];
            latest.sort_by_key(|(f, _, _)| order.iter().position(|o| o == f));
            let v: Vec<Variant> = if latest.is_empty() {
                // 读不到型号表（远程机器上 grep 不了之类）：用别名，CLI 自己指到最新
                order.iter().map(|a| Variant { id: a.to_string(), name: titled(a), efforts: efforts(CLAUDE_EFFORTS), ..Default::default() }).collect()
            } else {
                latest.iter().map(|(_, _, id)| Variant { id: id.clone(), name: claude_name(id), efforts: levels(id), ..Default::default() }).collect()
            };
            let settings: serde_json::Value = serde_json::from_str(settings.trim()).unwrap_or_default();
            // 设置里写的是别名（opus）或完整型号，都对到列表里的那一项
            let model = settings.get("model").and_then(|m| m.as_str()).map(|m| {
                let m = m.to_lowercase();
                v.iter().find(|x| x.id == m).or_else(|| v.iter().find(|x| order.iter().any(|a| m.contains(a) && x.id.contains(a)))).map_or(m.clone(), |x| x.id.clone())
            });
            let effort = settings.get("effortLevel").and_then(|e| e.as_str()).map(str::to_string);
            (v, model, effort)
        }
        "codex" => {
            let (cache, config) = out.split_once("@@CONFIG").unwrap_or((out, ""));
            let v: serde_json::Value = serde_json::from_str(cache.trim()).unwrap_or_default();
            let list = v.get("models").and_then(|m| m.as_array()).cloned().unwrap_or_default();
            let variants = list
                .iter()
                .filter(|m| m.get("visibility").and_then(|x| x.as_str()) != Some("hide"))
                .filter_map(|m| {
                    Some(Variant {
                        id: m.get("slug")?.as_str()?.to_string(),
                        name: m.get("display_name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                        efforts: m
                            .get("supported_reasoning_levels")
                            .and_then(|l| l.as_array())
                            .map(|l| l.iter().filter_map(|e| e.get("effort")?.as_str().map(str::to_string)).filter(|e| e != "persistent").collect())
                            .unwrap_or_default(),
                        ..Default::default()
                    })
                })
                .collect();
            let val = |k: &str| config.lines().find(|l| l.trim_start().starts_with(k) && l[k.len()..].trim_start().starts_with('=')).and_then(|l| l.split('=').nth(1)).map(|v| v.trim().trim_matches('"').to_string());
            (variants, val("model"), val("model_reasoning_effort"))
        }
        "kimi" => {
            let out = out.split("@@LIVE").next().unwrap_or(out);
            let variants = out
                .lines()
                .filter_map(|l| l.trim().strip_prefix("[models.").and_then(|r| r.strip_suffix(']')))
                .map(|id| id.trim_matches('"').to_string())
                .filter(|id| id.contains('/'))
                .map(|id| Variant { name: id.rsplit('/').next().unwrap_or(&id).to_string(), id, efforts: vec![], ..Default::default() })
                .collect();
            let default = out.lines().find_map(|l| l.trim().strip_prefix("default_model")).and_then(|r| r.split('=').nth(1)).map(|v| v.trim().trim_matches('"').to_string());
            (variants, default, None)
        }
        // agy models：「id<Tab>名字」一行一个，档位写在 id 后面（gemini-4-neon-high）：按型号并起来，档位单独选（agy 认 --effort）
        "agy" => {
            let mut variants: Vec<Variant> = vec![];
            for l in out.lines() {
                let Some((id, name)) = l.trim().split_once('\t') else { continue };
                let (id, name) = (id.trim(), name.trim());
                if id.is_empty() || id.contains(' ') {
                    continue;
                }
                let (base, eff) = match id.rsplit_once('-') {
                    Some((b, e)) if ALL_EFFORTS.contains(&e) => (b.to_string(), Some(e.to_string())),
                    _ => (id.to_string(), None),
                };
                // 只去掉括号里的档位（「Gemini Neon (High)」）；「Orchestrator (Neon)」「Orchestrator (Carbon)」括号里是型号，要留着，不然两个同名
                let name = match name.rsplit_once(" (") {
                    Some((b, e)) if ALL_EFFORTS.contains(&e.trim_end_matches(')').to_lowercase().as_str()) => b.to_string(),
                    _ => name.to_string(),
                };
                match variants.iter_mut().find(|v| v.id == base) {
                    Some(v) => v.efforts.extend(eff),
                    None => variants.push(Variant { id: base, name, efforts: eff.into_iter().collect(), ..Default::default() }),
                }
            }
            for v in &mut variants {
                v.efforts.sort_by_key(|e| ALL_EFFORTS.iter().position(|x| x == e));
                v.efforts.dedup();
            }
            // 列不出型号（要在图形界面里登录过）时，至少能选档位
            if variants.is_empty() {
                variants.push(Variant { id: String::new(), name: "默认型号".into(), efforts: efforts(AGY_EFFORTS), ..Default::default() });
            }
            (variants, None, None)
        }
        // 「id - 名字」一行一个（cursor-agent models）
        _ => {
            let mut default = None;
            let variants = out
                .lines()
                .filter_map(|l| {
                    let (id, name) = l.trim().split_once(" - ")?;
                    let id = id.trim().trim_start_matches(['*', '•', '-', ' ']).trim();
                    if id.is_empty() || id.contains(' ') {
                        return None;
                    }
                    let name = name.trim();
                    if name.contains("current") || name.contains("default") {
                        default = Some(id.to_string());
                    }
                    let name = name.split(" (").next().unwrap_or(name).to_string();
                    Some(Variant { id: id.to_string(), name, efforts: if cli == "agy" { efforts(AGY_EFFORTS) } else { vec![] }, ..Default::default() })
                })
                .collect::<Vec<_>>();
            // agy 列不出型号（要在图形界面里登录过）时，至少能选档位
            let variants = if variants.is_empty() && cli == "agy" { vec![Variant { id: String::new(), name: "默认型号".into(), efforts: efforts(AGY_EFFORTS), ..Default::default() }] } else { variants };
            (variants, default, None)
        }
    }
}

/// Kimi 用密钥登录的，它自己不会更新型号表：官方有、配置里没有的，补成几段加在配置后面（只加不改）。返回 (别名, 那一段)
fn kimi_missing(out: &str) -> Vec<(String, String)> {
    let Some((conf, live)) = out.split_once("@@LIVE") else { return vec![] };
    let Ok(live) = serde_json::from_str::<serde_json::Value>(live.trim()) else { return vec![] };
    // 哪个服务商的：[providers.X] 里地址是官方的那个
    let mut now = None;
    let Some(name) = conf.lines().map(str::trim).find_map(|l| {
        if l.starts_with('[') {
            now = l.strip_prefix("[providers.").and_then(|r| r.strip_suffix(']')).map(|n| n.trim_matches('"').to_string());
        }
        (l.starts_with("base_url") && l.contains("https://api.kimi.com/")).then(|| now.clone()).flatten()
    }) else { return vec![] };
    let plain = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !plain(&name) {
        return vec![];
    }
    live["data"].as_array().into_iter().flatten().filter_map(|m| {
        let id = m["id"].as_str().filter(|i| plain(i))?;
        let (alias, size) = (format!("{name}/{id}"), m["context_length"].as_u64()?);
        let head = format!("[models.\"{alias}\"]");
        if conf.lines().any(|l| l.trim() == head) {
            return None;
        }
        let show: String = m["display_name"].as_str().unwrap_or(id).chars().filter(|c| c.is_ascii_alphanumeric() || " ._-(),".contains(*c)).collect();
        let mut caps = vec![];
        for (on, cap) in [(m["supports_reasoning"] == true, "thinking"), (m["supports_thinking_type"] == "only", "always_thinking"), (m["supports_image_in"] == true, "image_in"), (m["supports_video_in"] == true, "video_in"), (true, "tool_use"), (m["supports_dynamic_tools"] == true, "dynamically_loaded_tools")] {
            if on {
                caps.push(format!("\"{cap}\""));
            }
        }
        let mut t = format!("\n{head}\nprovider = \"{name}\"\nmodel = \"{id}\"\nmax_context_size = {size}\ncapabilities = [ {} ]\ndisplay_name = \"{show}\"\n", caps.join(", "));
        let eff = &m["think_efforts"];
        let list: Vec<String> = eff["valid_efforts"].as_array().into_iter().flatten().filter_map(|e| e.as_str()).filter(|e| plain(e)).map(|e| format!("\"{e}\"")).collect();
        if !list.is_empty() {
            t += &format!("support_efforts = [ {} ]\n", list.join(", "));
            if let Some(d) = eff["default_effort"].as_str().filter(|d| plain(d)) {
                t += &format!("default_effort = \"{d}\"\n");
            }
        }
        Some((alias, t))
    }).collect()
}

/// 补进配置：写之前再看一眼有没有，两边同时刷新也不会加两遍
fn kimi_add_command(add: &[(String, String)]) -> String {
    let one = |(alias, t): &(String, String)| format!("grep -qF '[models.\"{alias}\"]' $C || printf '%s' '{t}' >> $C");
    format!("C=~/.kimi-code/config.toml; [ -f $C ] && {{ {}; }}; cat $C", add.iter().map(one).collect::<Vec<_>>().join("; "))
}

/// 给装了的模型读型号列表（同时进行）
fn fill_variants(models: &mut [LocalModel], host: Option<&Host>) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    std::thread::scope(|s| {
        for m in models.iter_mut().filter(|m| m.kind != "none") {
            let shell = &shell;
            s.spawn(move || {
                let Some(cmd) = variants_command(m.cli()) else { return };
                let ask = |cmd: &str| {
                    let mut c = Command::new(shell);
                    match host {
                        Some(h) => c.args(["-l", "-i", "-c", &format!("ssh {} '{}'", ssh_args(h, false).join(" "), remote_command(cmd))]),
                        None => c.args(["-l", "-i", "-c", cmd]),
                    };
                    c.current_dir(home());
                    run_with_timeout(c, 40)
                };
                let mut out = ask(cmd).unwrap_or_default();
                if m.cli() == "kimi" {
                    let add = kimi_missing(&out);
                    if !add.is_empty() {
                        out = ask(&kimi_add_command(&add)).filter(|o| o.contains("[models.")).unwrap_or(out);
                    }
                }
                let (v, d, e) = parse_variants(m.cli(), &out);
                (m.variants, m.default_variant, m.default_effort) = (v, d, e);
            });
        }
    });
}

impl LocalModel {
    /// 命令名：codex@mini → codex
    pub fn cli(&self) -> &str {
        self.id.split('@').next().unwrap_or(&self.id)
    }
}

/// 去掉账号密码，只留主机:端口；带账号的注明一下
pub fn mask_proxy(url: &str) -> String {
    let rest = url.split("://").nth(1).unwrap_or(url).trim_end_matches('/');
    match rest.rsplit_once('@') {
        Some((_, host)) => format!("{host}（带账号）"),
        None => rest.to_string(),
    }
}

fn host_port(url: &str) -> Option<String> {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let rest = rest.rsplit_once('@').map_or(rest, |(_, h)| h);
    Some(rest.split('/').next()?.to_string()).filter(|h| h.contains(':'))
}

fn reachable(url: &str) -> Option<bool> {
    let addr = host_port(url)?.to_socket_addrs().ok()?.next()?;
    Some(TcpStream::connect_timeout(&addr, Duration::from_millis(800)).is_ok())
}

/// 这家模型现在连得上吗：按检测时记下的地址、代理访问一次。代理带账号的没存下来，测不了
pub fn online(m: &LocalModel) -> Option<bool> {
    let claude = m.cli() == "claude";
    let url = claude.then(claude_base_url).flatten().or_else(|| Some(format!("https://{}", m.endpoint.as_deref()?)))?;
    let proxy = claude.then(claude_settings_proxy).flatten().or_else(|| m.proxy.clone());
    if proxy.as_deref().is_some_and(|p| p.ends_with("（带账号）")) {
        return None;
    }
    Some(reach(&url, proxy.as_deref()))
}

/// KEY=VALUE 格式的环境文件里取代理
fn proxy_in_env_file(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut found = HashMap::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches("export ").trim();
        if let Some((k, v)) = line.split_once('=') {
            found.insert(k.trim().to_ascii_uppercase(), v.trim().trim_matches(|c| c == '"' || c == '\'').to_string());
        }
    }
    ["HTTPS_PROXY", "ALL_PROXY", "HTTP_PROXY"].iter().find_map(|k| found.get(*k).cloned()).filter(|v| !v.is_empty())
}

fn expand(p: &str) -> String {
    p.replacen("~", &home().to_string_lossy(), 1).replace("$HOME", &home().to_string_lossy())
}

/// 从 shell 函数体里找：加载了哪个环境文件、启动前跑了哪个检查脚本
fn read_function(body: &str) -> (Option<String>, Option<String>) {
    let mut env_file = None;
    let mut precheck = None;
    for line in body.lines().map(str::trim) {
        // 函数里直接写的 HTTPS_PROXY=... 也算
        if let Some(i) = line.to_ascii_uppercase().find("HTTPS_PROXY=") {
            let v: String = line[i + 12..].chars().take_while(|c| !c.is_whitespace() && *c != ';' && *c != '"').collect();
            if !v.is_empty() && env_file.is_none() {
                env_file = Some(format!("inline:{v}"));
            }
        }
        if let Some(f) = line.strip_prefix(". ").or_else(|| line.strip_prefix("source ")) {
            // 路径可能带引号：. "$HOME/.gemini/proxy.env"
            env_file.get_or_insert_with(|| expand(f.split_whitespace().next().unwrap_or("").trim_matches(|c| c == '"' || c == '\'')));
        } else if line.contains("|| return") || line.contains("|| exit") {
            let cmd = line.split("||").next().unwrap_or("").trim();
            if !cmd.is_empty() && !cmd.starts_with("command ") {
                precheck.get_or_insert_with(|| cmd.to_string());
            }
        }
    }
    (env_file, precheck)
}

/// Claude Code 自己的 settings.json 里配的代理优先于 shell
fn claude_settings_proxy() -> Option<String> {
    let text = std::fs::read_to_string(home().join(".claude/settings.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let env = v.get("env")?;
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "HTTP_PROXY"]
        .iter()
        .find_map(|k| env.get(*k)?.as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
}

fn version(path: &str) -> Option<String> {
    let mut child = Command::new(path).arg("--version").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    for _ in 0..40 {
        if let Ok(Some(_)) = child.try_wait() {
            let out = child.wait_with_output().ok()?;
            let text = String::from_utf8_lossy(&out.stdout);
            let line = text.lines().find(|l| !l.trim().is_empty())?.trim();
            // 只留版本号那一截
            return line.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).or(Some(line)).map(str::to_string);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    None
}

/// 用一次登录 shell 把所有 CLI 都查一遍，再并行查版本和代理连通。
/// 查本机模型并逐个试一句
pub fn detect() -> Vec<LocalModel> {
    let mut models = discover();
    verify(&mut models, None, &|_| {});
    models
}

/// 只查装了哪些、怎么启动、走什么代理、有哪些型号（快，不试）
pub fn discover() -> Vec<LocalModel> {
    let mut models = discover_base();
    fill_variants(&mut models, None);
    models
}

fn discover_base() -> Vec<LocalModel> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let names: Vec<&str> = CLIS.iter().map(|c| c.0).collect();
    let script = format!(
        r#"for c in {}; do print -r -- "@@$c|$(whence -w $c 2>/dev/null)|$(whence -p $c 2>/dev/null)"; [[ "$(whence -w $c)" == *function ]] && functions $c; [[ "$(whence -w $c)" == *alias ]] && alias $c; done; print -r -- "@@BASE|$ANTHROPIC_BASE_URL"; print -r -- "@@ENV|${{HTTPS_PROXY:-$https_proxy}}|${{ALL_PROXY:-$all_proxy}}|${{HTTP_PROXY:-$http_proxy}}""#,
        names.join(" ")
    );
    let out = Command::new(&shell)
        .args(["-l", "-i", "-c", &script])
        .current_dir(home())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();

    // 按 @@ 分段：每个 CLI 一段，函数体跟在后面
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in out.lines() {
        if let Some(head) = line.strip_prefix("@@") {
            sections.push((head.to_string(), String::new()));
        } else if let Some(last) = sections.last_mut() {
            last.1.push_str(line);
            last.1.push('\n');
        }
    }
    let shell_proxy = sections.iter().find(|s| s.0.starts_with("ENV|")).and_then(|s| {
        s.0.split('|').skip(1).find(|v| !v.is_empty()).map(str::to_string)
    });

    let shell_base = sections.iter().find_map(|s| s.0.strip_prefix("BASE|")).map(str::trim).filter(|s| s.starts_with("http")).map(str::to_string);
    let handles: Vec<_> = CLIS
        .iter()
        .map(|(id, name, _)| {
            let sec = sections.iter().find(|s| s.0.split('|').next() == Some(*id)).cloned();
            let shell_proxy = shell_proxy.clone();
            let shell_base = shell_base.clone();
            let (id, name) = (id.to_string(), name.to_string());
            std::thread::spawn(move || {
                let (head, body) = sec.unwrap_or_default();
                let mut parts = head.split('|');
                parts.next();
                let kind = parts.next().unwrap_or("").rsplit(": ").next().unwrap_or("none").trim().to_string();
                let path = parts.next().map(str::trim).filter(|p| !p.is_empty()).map(str::to_string);
                let kind = if kind.is_empty() { "none".to_string() } else { kind };

                let (mut proxy, mut proxy_from) = (shell_proxy.clone(), shell_proxy.as_ref().map(|_| "终端环境变量".to_string()));
                let mut precheck = None;
                let launch = match kind.as_str() {
                    "function" => {
                        let (env_file, pre) = read_function(&body);
                        precheck = pre;
                        if let Some(v) = env_file.as_deref().and_then(|f| f.strip_prefix("inline:")) {
                            proxy = Some(v.to_string());
                            proxy_from = Some(format!(".zshrc 里的 {id} 函数"));
                        } else if let Some(f) = env_file {
                            if let Some(p) = proxy_in_env_file(Path::new(&f)) {
                                proxy = Some(p);
                                proxy_from = Some(tilde(&f));
                            }
                        }
                        ".zshrc 里的函数".to_string()
                    }
                    "alias" => format!("别名：{}", body.trim()),
                    "command" => "直接运行".to_string(),
                    _ => "没装".to_string(),
                };
                if id == "claude" {
                    if let Some(p) = claude_settings_proxy() {
                        proxy = Some(p);
                        proxy_from = Some("~/.claude/settings.json".into());
                    }
                }
                let proxy_ok = proxy.as_deref().and_then(reachable);
                let url = if id == "claude" { claude_base_url().or(shell_base.clone()) } else { None }.unwrap_or_else(|| endpoint(&id).to_string());
                let reach_ok = (kind != "none").then(|| reach(&url, proxy.as_deref()));
                LocalModel {
                    reach_ok,
                    endpoint: Some(url.split("://").nth(1).unwrap_or(&url).trim_end_matches('/').to_string()),
                    version: path.as_deref().and_then(version),
                    path: path.map(|p| tilde(&p)),
                    proxy: proxy.as_deref().map(mask_proxy),
                    proxy_from,
                    proxy_ok,
                    precheck: precheck.map(|p| tilde(&expand(&p))),
                    host: None,
                    launch,
                    kind,
                    id,
                    name,
                    ..Default::default()
                }
            })
        })
        .collect();
    handles.into_iter().filter_map(|h| h.join().ok()).collect()
}

// ---------- 真发一句话试 ----------
// 网络通不代表能用（没登录、额度用完、key 失效、中转换了别家模型），所以给每个模型发一句「只回复 ok」，回得上来才算能用。

const TRIAL_SECS: u64 = 100;

/// 各 CLI 一次性问一句的命令（都是固定文本，不带用户输入）
fn trial_command(cli: &str) -> Option<&'static str> {
    Some(match cli {
        "claude" => r#"claude -p "只回复 ok" --max-turns 1 --output-format json"#,
        "codex" => r#"codex exec --skip-git-repo-check -s read-only "只回复 ok""#,
        "agy" => r#"agy -p "只回复 ok" --print-timeout 80s"#,
        "gemini" => r#"gemini -p "只回复 ok""#,
        "kimi" => r#"kimi -p "只回复 ok""#,
        "cursor-agent" => r#"cursor-agent -p "只回复 ok" --trust --output-format text"#,
        _ => return None,
    })
}

fn trial_script(cli: &str) -> Option<String> {
    trial_script_with(cli, "")
}

/// 指定型号再试一句（flags 是 spec_flags 拼出来的「 --model xxx」）
fn trial_script_with(cli: &str, flags: &str) -> Option<String> {
    Some(format!("cd /tmp 2>/dev/null || cd; {}{flags} < /dev/null 2>&1; print -r -- \"@@EXIT|$?\"", trial_command(cli)?))
}

/// 各 CLI 自己的升级命令（都不用交互；kimi 要 -y 跳过确认）
pub fn update_command(cli: &str) -> Option<&'static str> {
    Some(match cli {
        "claude" => "claude update",
        "codex" => "codex update",
        "agy" => "agy update",
        "kimi" => "kimi update -y",
        "cursor-agent" => "cursor-agent update",
        _ => return None,
    })
}

/// 在本机或远程机器的登录交互 shell 里跑一段（codex、agy 是 .zshrc 里的函数），带超时
pub fn run_on(host: Option<&Host>, script: &str, secs: u64) -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut c = Command::new(shell);
    match host {
        Some(h) => c.args(["-l", "-i", "-c", &format!("ssh {} '{}'", ssh_args(h, false).join(" "), remote_command(script))]),
        None => c.args(["-l", "-i", "-c", script]),
    };
    c.current_dir(home());
    run_with_timeout(c, secs)
}

/// 「2.1.308 (Claude Code)」「codex-cli 0.177.4」→ 版本号：第一个以数字开头的词
pub fn pick_version(out: &str) -> Option<String> {
    out.lines().next()?.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).map(str::to_string)
}

/// 本机 agy 自己的默认型号和档位（settings.json 里「"model": "Gemini 4 Neon (High)"」）：
/// 没选档位的任务按这个跑，页面上照这个显示。每次现读，用户在 agy 里 /model 改了也跟着变
pub fn agy_default(variants: &[Variant]) -> Option<(String, String)> {
    let t = std::fs::read_to_string(home().join(".gemini/antigravity-cli/settings.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    agy_default_of(v.get("model")?.as_str()?, variants)
}

fn agy_default_of(name: &str, variants: &[Variant]) -> Option<(String, String)> {
    let (base, eff) = name.trim().rsplit_once(" (")?;
    let eff = eff.trim_end_matches(')').trim().to_lowercase();
    // 名字前后版本可能写法不同（设置里「Gemini 4 Neon」、型号表里「Gemini Neon」）：去掉单独的数字再比
    let norm = |s: &str| s.split_whitespace().filter(|w| !w.chars().all(|c| c.is_ascii_digit())).collect::<Vec<_>>().join(" ").to_lowercase();
    let v = variants.iter().find(|v| v.name == base.trim()).or_else(|| variants.iter().find(|v| norm(&v.name) == norm(base)))?;
    v.efforts.contains(&eff).then(|| (v.id.clone(), eff))
}

/// 升级后刷新这台机器上各模型的型号表，新型号马上能选
pub fn refresh_variants(models: &mut [LocalModel], host: Option<&Host>) {
    fill_variants(models, host);
}

/// 跑命令，超时就杀掉返回 None
fn run_with_timeout(mut cmd: Command, secs: u64) -> Option<String> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null()).spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
        s
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if child.try_wait().ok()?.is_some() {
            return reader.join().ok();
        }
        if std::time::Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// 输出里的 key、带账号的地址打码，只留一行、不超过 80 字
fn scrub(line: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for w in line.split_whitespace() {
        let w = if w.contains("://") && w.contains('@') { format!("{}://***@{}", w.split("://").next().unwrap_or(""), w.rsplit('@').next().unwrap_or("")) } else { w.to_string() };
        out.push(if w.starts_with("sk-") || (w.len() > 32 && w.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) { "***".into() } else { w });
    }
    out.join(" ").chars().take(80).collect()
}

/// 看试的结果：能不能用、实际是哪个模型、用不了的原因
pub fn judge(cli: &str, out: Option<&str>) -> (bool, Option<String>, Option<String>) {
    let Some(out) = out else { return (false, None, Some(format!("等了 {TRIAL_SECS} 秒没回"))) };
    let (body, code) = match out.rsplit_once("@@EXIT|") {
        Some((b, c)) => (b, c.trim().parse::<i32>().unwrap_or(1)),
        None => (out, 1),
    };
    let last = body.lines().rev().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('{')).map(scrub);
    if cli == "claude" {
        // --output-format json：看是谁回的话；名字叫 Claude Code、实际不是 Claude 的不算
        let json = body.lines().rev().find_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok().filter(|v| v.get("type").is_some()));
        if let Some(v) = json {
            let model = v.get("modelUsage").and_then(|m| m.as_object()).and_then(|m| m.keys().next().cloned());
            let text = v.get("result").and_then(|r| r.as_str()).unwrap_or("");
            if v.get("is_error").and_then(|e| e.as_bool()) == Some(true) {
                return (false, model, Some(scrub(text.lines().next().unwrap_or("出错了"))));
            }
            if let Some(m) = model.as_deref().filter(|m| !m.to_lowercase().contains("claude")) {
                return (false, model.clone(), Some(format!("实际用的是 {m}，不是 Claude")));
            }
            let ok = text.to_lowercase().contains("ok");
            return (ok, model, (!ok).then(|| "回复不对".to_string()));
        }
        return (false, None, last.or(Some("没有回复".into())));
    }
    // 最后一句就是模型回的「ok」也算能用：有的机器上 CLI 结束时跑的 hook 出错，退出码不是 0，但模型确实回上来了
    let replied_ok = last.as_deref().map(|l| l.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case("ok")).unwrap_or(false);
    if (code == 0 && body.to_lowercase().contains("ok")) || replied_ok {
        (true, None, None)
    } else {
        (false, None, last.or(Some("没有回复".into())))
    }
}

/// 给装了的模型各发一句话试（同时进行），每试完一个就回调一次，界面可以逐行出结果。服务地址都连不上的就不用试了
pub fn verify(models: &mut [LocalModel], host: Option<&Host>, done: &(dyn Fn(&LocalModel) + Sync)) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    std::thread::scope(|s| {
        for m in models.iter_mut() {
            let shell = &shell;
            s.spawn(move || {
                if m.kind == "none" {
                    return;
                }
                // 服务地址连不上也照样真试一句：有的 CLI 自己在函数里挂代理（agy 读 ~/.gemini/proxy.env），
                // 我们测连通时看不到，会误判。真试回得上来就算能用；回不上来再把「连不上」当原因
                if let Some(script) = trial_script(m.cli()) {
                    let mut cmd = Command::new(shell);
                    match host {
                        Some(h) => cmd.args(["-l", "-i", "-c", &format!("ssh {} '{}'", ssh_args(h, false).join(" "), remote_command(&script))]),
                        None => cmd.args(["-l", "-i", "-c", &script]),
                    };
                    cmd.current_dir(home());
                    let (ok, model, fail) = judge(m.cli(), run_with_timeout(cmd, TRIAL_SECS).as_deref());
                    let fail = match (ok, m.reach_ok) {
                        (false, Some(false)) => Some(format!("连不上 {}", m.endpoint.as_deref().unwrap_or("服务地址"))),
                        _ => fail,
                    };
                    // 没登录过，或者登录存在那台机器的钥匙串里、SSH 进去读不到（锁着），都会说没登录；写进 .zshrc 的 token 两种都管用
                    let fail = match (host, &fail) {
                        (Some(_), Some(f)) if m.cli() == "claude" && f.contains("Not logged in") => {
                            Some("那台机器上没有能用的 Claude 登录。在那台机器上运行 claude setup-token 登录，再把得到的 token 写进它的 ~/.zshrc（export CLAUDE_CODE_OAUTH_TOKEN=…），然后点「重新检测」".to_string())
                        }
                        _ => fail,
                    };
                    (m.works, m.actual_model, m.fail) = (Some(ok), model, fail);
                    // 这家能用：每个型号也各试一句（同时进行），选模型时把用不了的收起来
                    if ok && m.variants.len() > 1 && matches!(m.cli(), "claude" | "codex" | "agy") {
                        let cli = m.cli().to_string();
                        std::thread::scope(|vs| {
                            for v in m.variants.iter_mut().filter(|v| safe_arg(&v.id)) {
                                let (cli, shell) = (&cli, shell);
                                vs.spawn(move || {
                                    let Some(script) = trial_script_with(cli, &spec_flags(cli, Some(&v.id), None)) else { return };
                                    let mut cmd = Command::new(shell);
                                    match host {
                                        Some(h) => cmd.args(["-l", "-i", "-c", &format!("ssh {} '{}'", ssh_args(h, false).join(" "), remote_command(&script))]),
                                        None => cmd.args(["-l", "-i", "-c", &script]),
                                    };
                                    cmd.current_dir(home());
                                    let (vok, _, vfail) = judge(cli, run_with_timeout(cmd, TRIAL_SECS).as_deref());
                                    (v.works, v.fail) = (Some(vok), vfail);
                                });
                            }
                        });
                    }
                } else {
                    return;
                }
                done(m);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn agy_models_keep_model_names_in_brackets() {
        let out = "Fetching available models...\ngemini-4-neon-high\tGemini Neon (High)\ngemini-4-neon-low\tGemini Neon (Low)\ngemini-helium-high\tGemini Helium (High)\ngemini-pro-orchestrator-neon\tOrchestrator (Neon)\ngemini-pro-orchestrator\tOrchestrator (Carbon)\n";
        let (v, _, _) = parse_variants("agy", out);
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, vec!["Gemini Neon", "Gemini Helium", "Orchestrator (Neon)", "Orchestrator (Carbon)"]);
        assert_eq!(v[0].efforts, vec!["low", "high"]);
        // 设置里写的「Gemini 4 Neon (High)」也认得出是型号表里的「Gemini Neon」
        assert_eq!(agy_default_of("Gemini 4 Neon (High)", &v), Some(("gemini-4-neon".to_string(), "high".to_string())));
    }

    use super::*;

    #[test]
    fn judge_counts_ok_reply_even_if_exit_code_fails() {
        assert!(judge("codex", Some("tokens used\n5,293\nok\n@@EXIT|1")).0);
        assert!(judge("agy", Some("ok\n@@EXIT|0")).0);
        assert!(!judge("codex", Some("error: not logged in\n@@EXIT|1")).0);
    }

    #[test]
    fn picks_versions() {
        assert_eq!(pick_version("2.1.308 (Claude Code)").as_deref(), Some("2.1.308"));
        assert_eq!(pick_version("codex-cli 0.177.4").as_deref(), Some("0.177.4"));
        assert_eq!(pick_version("2026.11.22-e9042b2\n").as_deref(), Some("2026.11.22-e9042b2"));
        assert_eq!(pick_version("zsh: command not found: x"), None);
    }

    #[test]
    fn reads_claude_models_from_cli() {
        let out = "{\"model\":\"opus\",\"effortLevel\":\"high\"}\n@@MODELS\nclaude-fable-5\nclaude-fable-5-1\nclaude-fable-5-2\nclaude-haiku-4-5\nclaude-haiku-5-5\nclaude-opus-4-20250514\nclaude-opus-5\nclaude-opus-5-5\nclaude-sonnet-5-5\n";
        let (v, d, e) = parse_variants("claude", out);
        let names: Vec<(&str, &str)> = v.iter().map(|x| (x.id.as_str(), x.name.as_str())).collect();
        assert_eq!(names, vec![("claude-opus-5-5", "Opus 5.5"), ("claude-sonnet-5-5", "Sonnet 5.5"), ("claude-haiku-5-5", "Haiku 5.5"), ("claude-fable-5-2", "Fable 5.2")]);
        assert_eq!((d.as_deref(), e.as_deref()), (Some("claude-opus-5-5"), Some("high")));
        assert_eq!(claude_name("claude-opus-5"), "Opus 5");
        // 读不到型号表：退回别名
        let (v, _, _) = parse_variants("claude", "{}");
        assert_eq!(v[0].id, "opus");
    }
    #[test]
    fn claude_levels_follow_its_own_catalog() {
        let out = r#"{}
@@MODELS
claude-opus-4-6
claude-haiku-4-5
claude-sonnet-9
@@CATALOG
{"catalog":{"config":{"models":[
 {"id":"claude-opus-4-6","thinking":{"type":"effort","effort_options":[{"id":"low"},{"id":"high"},{"id":"max"}]}},
 {"id":"claude-haiku-4-5-20251001","thinking":{"type":"none"}},
 {"id":"claude-sonnet-9","thinking":{"type":"effort"}}]}}}"#;
        let (v, _, _) = parse_variants("claude", out);
        let of = |id: &str| v.iter().find(|x| x.id == id).unwrap().efforts.join("/");
        assert_eq!(of("claude-opus-4-6"), "low/high/max");
        assert_eq!(of("claude-haiku-4-5"), "");
        assert_eq!(of("claude-sonnet-9"), "low/medium/high/xhigh/max");
    }


    #[test]
    fn builds_spec_flags() {
        assert_eq!(spec_flags("claude", Some("opus"), Some("high")), " --model opus --effort high");
        assert_eq!(spec_flags("codex", Some("gpt-6.3-astra"), Some("xhigh")), " -m gpt-6.3-astra -c model_reasoning_effort=xhigh");
        assert_eq!(spec_flags("kimi", Some("kimi-for-coding/k3"), Some("high")), " -m kimi-for-coding/k3");
        // 带空格、引号、$ 的一律不拼
        assert_eq!(spec_flags("claude", Some("opus; rm -rf ~"), Some("$(x)")), "");
        assert_eq!(spec_flags("agy", None, None), "");
        let (v, _, _) = parse_variants("agy", "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\ngemini-4-neon-low\tGemini 4 Neon (Low)\ngemini-pro-orchestrator-neon\tOrchestrator (Neon)\n");
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].id.as_str(), v[0].name.as_str(), v[0].efforts.clone()), ("gemini-4-neon", "Gemini 4 Neon", vec!["low".to_string(), "high".to_string()]));
        assert_eq!(v[1].id, "gemini-pro-orchestrator-neon");
        let (v, d, e) = parse_variants("codex", r#"{"models":[{"slug":"gpt-a","display_name":"A","visibility":"list","supported_reasoning_levels":[{"effort":"low"},{"effort":"persistent"}]},{"slug":"gpt-h","visibility":"hide"}]}
@@CONFIG
model = "gpt-a"
model_reasoning_effort = "high""#);
        assert_eq!((v.len(), v[0].efforts.clone(), d.as_deref(), e.as_deref()), (1, vec!["low".to_string()], Some("gpt-a"), Some("high")));
    }

    #[test]
    fn judges_trial_output() {
        let real = r#"{"type":"result","is_error":false,"result":"ok","modelUsage":{"claude-sonnet-5-5":{}}}"#;
        assert_eq!(judge("claude", Some(&format!("{real}\n@@EXIT|0"))), (true, Some("claude-sonnet-5-5".into()), None));
        // 走中转、实际不是 Claude
        let relay = format!("Claude Code doesn't recognize the model\n{}\n@@EXIT|0", real.replace("claude-sonnet-5-5", "gpt-5.6-sol"));
        let (ok, model, fail) = judge("claude", Some(&relay));
        assert!(!ok && model.as_deref() == Some("gpt-5.6-sol") && fail.unwrap().contains("不是 Claude"));
        assert_eq!(judge("codex", Some("tokens used 12\nok\n@@EXIT|0")).0, true);
        let (ok, _, fail) = judge("kimi", Some("Error: not logged in, token sk-abcdefghijklmnop\n@@EXIT|1"));
        assert!(!ok && fail.as_deref() == Some("Error: not logged in, token ***"));
        assert_eq!(judge("agy", None).2.as_deref(), Some("等了 100 秒没回"));
    }

    #[test]
    fn new_kimi_models_are_added_to_its_config() {
        let conf = "default_model = \"code/k3\"\n[providers.code]\ntype = \"kimi\"\napi_key = \"x\"\nbase_url = \"https://api.kimi.com/coding/v1\"\n\n[models.\"code/k3\"]\nmodel = \"k3\"\n";
        let live = r#"{"data":[{"id":"k3","context_length":1},{"id":"k9-flash","display_name":"K9 \"Flash'","context_length":1048576,"supports_reasoning":true,"supports_thinking_type":"only","supports_image_in":true,"supports_video_in":false,"think_efforts":{"valid_efforts":["low","high"],"default_effort":"high"}},{"id":"bad'; rm","context_length":1}]}"#;
        let out = format!("{conf}@@LIVE\n{live}");
        let add = kimi_missing(&out);
        assert_eq!(add.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), ["code/k9-flash"]);
        assert!(add[0].1.contains("display_name = \"K9 Flash\"") && add[0].1.contains("capabilities = [ \"thinking\", \"always_thinking\", \"image_in\", \"tool_use\" ]"), "{}", add[0].1);
        // 只读配置那一段；密钥登录以外的（没有官方地址）、没问到的，都不动
        assert_eq!(parse_variants("kimi", &out).0.len(), 1);
        assert!(kimi_missing(conf).is_empty() && kimi_missing(&format!("{conf}@@LIVE\n")).is_empty());
        assert!(kimi_missing(&out.replace("api.kimi.com", "example.com")).is_empty());
        // 真的写一次：加两遍也只有一段
        let dir = std::env::temp_dir().join(format!("yade-kimi-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".kimi-code")).unwrap();
        let f = dir.join(".kimi-code/config.toml");
        std::fs::write(&f, conf).unwrap();
        for _ in 0..2 {
            assert!(Command::new("/bin/zsh").args(["-f", "-c", &kimi_add_command(&add)]).env("HOME", &dir).output().unwrap().status.success());
        }
        let now = std::fs::read_to_string(&f).unwrap();
        assert!(now.starts_with(conf) && now.matches("[models.\"code/k9-flash\"]").count() == 1);
        assert_eq!(parse_variants("kimi", &now).0.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn masks_credentials() {
        assert_eq!(mask_proxy("http://user:pass@1.2.3.4:22363"), "1.2.3.4:22363（带账号）");
        assert_eq!(mask_proxy("http://127.0.0.1:8001"), "127.0.0.1:8001");
        assert_eq!(host_port("http://u:p@1.2.3.4:9/").as_deref(), Some("1.2.3.4:9"));
    }

    #[test]
    fn base64_matches_standard() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64("看一下 \"登录\" $HOME".as_bytes()), "55yL5LiA5LiLICLnmbvlvZUiICRIT01F");
        assert!(valid_target("me@192.168.1.20"));
        assert!(!valid_target("-oProxyCommand=x"));
        assert!(!valid_target("a b@c"));
    }

    #[test]
    fn classifies_ssh_errors() {
        assert!(classify_ssh_error("user@1.2.3.4: Permission denied (publickey,password).").starts_with("AUTH|"));
        assert!(classify_ssh_error("Host key verification failed.").starts_with("HOSTKEY|"));
        assert!(classify_ssh_error("ssh: connect to host 1.2.3.4 port 22: Operation timed out").starts_with("NET|"));
        assert_eq!(fix_command("AUTH", "a@1.2.3.4", 22).as_deref(), Some("ssh-copy-id -p 22 a@1.2.3.4"));
        assert_eq!(fix_command("AUTH", "a@1.2.3.4;rm", 22), None);
    }

    #[test]
    fn reads_function_body() {
        let (q, _) = read_function("agy () {\n\tif [ -r \"$HOME/.gemini/proxy.env\" ]\n\tthen\n\t\t(\n\t\t\tset -a\n\t\t\t. \"$HOME/.gemini/proxy.env\"\n\t\t\tset +a\n\t\t\tcommand agy \"$@\"\n\t\t)\n\tfi\n}\n");
        assert!(q.as_deref().is_some_and(|f| f.ends_with("/.gemini/proxy.env") && !f.contains('"')));
        let body = "codex () {\n\t~/.codex/proxy-tunnel.sh || return 1\n\t(\n\t\tset -a\n\t\t. ~/.codex/proxy.env\n\t\tset +a\n\t\tcommand codex \"$@\"\n\t)\n}\n";
        let (env, pre) = read_function(body);
        assert!(env.unwrap().ends_with("/.codex/proxy.env"));
        assert_eq!(pre.as_deref(), Some("~/.codex/proxy-tunnel.sh"));
    }
}

// ---------- 远程机器（SSH）----------
// 项目和代码放在远程机器上，模型在那台机器的登录 shell 里按名字启动，
// 所以代理、.zshrc 里的函数都按那台机器自己的来。只用 SSH 密钥登录，ADE 不存密码。

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Host {
    pub id: String,
    pub name: String,
    /// user@ip
    pub target: String,
    pub port: u16,
    /// 远程的家目录，建项目目录用
    pub home: String,
}

/// 地址只允许 user@host 这种字符，防止被当成 ssh 参数
pub fn valid_target(t: &str) -> bool {
    !t.is_empty() && !t.starts_with('-') && t.chars().all(|c| c.is_ascii_alphanumeric() || "._@-".contains(c))
}

/// 标准 base64，用来把脚本和参数原样带到远程，不用操心引号
pub fn b64(data: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, b)| n | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// 在远程机器的登录 zsh 里跑一段脚本（脚本整段 base64 过去）
pub fn remote_command(script: &str) -> String {
    format!(r#"exec zsh -l -i -c "$(echo {} | base64 -d)""#, b64(script.as_bytes()))
}

/// 在远程机器上开任务的整条命令（在本机登录 shell 里执行）：ssh 过去，进项目目录，按名字调用模型。
/// 目录和问题都 base64 过去，问题里有引号、$、中文都不会坏。
pub fn remote_launch(h: &Host, dir: &str, id: &str, prompt: &str, command: &str) -> String {
    let inner = format!(
        "D=$(echo {} | base64 -d); mkdir -p \"$D\" && cd \"$D\" || exit 1\nYADE_SESSION={id}\nYADE_PROMPT=$(echo {} | base64 -d)\n{command}",
        b64(dir.as_bytes()),
        b64(prompt.as_bytes()),
    );
    format!("ssh {} '{}'", ssh_args(h, true).join(" "), remote_command(&inner))
}

pub fn ssh_args(h: &Host, tty: bool) -> Vec<String> {
    let mut a = vec!["-o".into(), "BatchMode=yes".into(), "-o".into(), "ConnectTimeout=20".into(), "-o".into(), "ServerAliveInterval=30".into()];
    if tty {
        a.push("-t".into());
    }
    a.extend(["-p".into(), h.port.to_string(), h.target.clone()]);
    a
}

/// 连接失败的原因分几类，界面按类给出下一步。错误文本格式：「类别|ssh 原话」
pub fn classify_ssh_error(stderr: &str) -> String {
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh 失败").trim();
    let kind = if stderr.contains("Permission denied") || stderr.contains("Too many authentication failures") {
        "AUTH"
    } else if stderr.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
        "HOSTKEY_CHANGED"
    } else if stderr.contains("Host key verification failed") || stderr.contains("No ED25519 host key is known") || stderr.contains("host key is not known") {
        "HOSTKEY"
    } else if ["Could not resolve hostname", "timed out", "No route to host", "Connection refused", "Network is unreachable", "Connection closed"]
        .iter()
        .any(|k| stderr.contains(k))
    {
        "NET"
    } else if stderr.contains("zsh: command not found") || stderr.contains("zsh: No such file") {
        "SHELL"
    } else {
        "OTHER"
    };
    format!("{kind}|{last}")
}

/// 跑一次远程命令，拿标准输出。和终端一样走本机登录 shell：ssh agent、~/.ssh/config 的别名和代理都照常生效
pub fn ssh_run(h: &Host, script: &str) -> anyhow::Result<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let cmd = format!("ssh {} '{}'", ssh_args(h, false).join(" "), remote_command(script));
    let out = Command::new(shell).args(["-l", "-i", "-c", &cmd]).current_dir(home()).stdin(Stdio::null()).output()?;
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    if !out.status.success() && !stdout.contains("@@") {
        anyhow::bail!(classify_ssh_error(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(stdout)
}

/// 在远程机器上准备好代码：仓库放在 ~/handoff/<仓库名>（和 mini-handoff 交接用同一个目录），
/// 没有就 clone，有就 fetch，再切到和本机一样的分支（只快进，不强制覆盖那边没提交的改动）。
/// 那台机器上这个仓库正在交接跑的时候不动它。返回 (目录, 状态)，状态：ok / dirty / nobranch / busy / clone
pub fn prepare_repo(h: &Host, repo: &str, url: &str, branch: &str) -> anyhow::Result<(String, String, String)> {
    let script = format!(
        r#"N=$(echo {n} | base64 -d); U=$(echo {u} | base64 -d); B=$(echo {b} | base64 -d)
R=$HOME/handoff/$N; S=$HOME/.handoff/$N
if [ -f $S/pid ] && kill -0 $(cat $S/pid) 2>/dev/null; then print -r -- "@@R|$R|busy|"; exit 0; fi
mkdir -p $HOME/handoff
if [ ! -d $R/.git ]; then git clone -q "$U" $R >/dev/null 2>&1 || {{ print -r -- "@@R|$R|clone|"; exit 0; }}; fi
cd $R; git fetch -q origin >/dev/null 2>&1
st=ok
if ! git rev-parse -q --verify "refs/remotes/origin/$B" >/dev/null; then st=nobranch
elif [ -n "$(git status --porcelain --untracked-files=no)" ]; then st=dirty
elif git rev-parse -q --verify "refs/heads/$B" >/dev/null; then git checkout -q "$B" 2>/dev/null && git merge -q --ff-only "origin/$B" >/dev/null 2>&1 || st=diverged
else git checkout -q -b "$B" "origin/$B" 2>/dev/null || st=diverged; fi
print -r -- "@@R|$R|$st|$(git rev-parse --abbrev-ref HEAD) $(git log -1 --format='%h %cr' 2>/dev/null)""#,
        n = b64(repo.as_bytes()),
        u = b64(url.as_bytes()),
        b = b64(branch.as_bytes()),
    );
    let out = ssh_run(h, &script)?;
    let line = out.lines().find_map(|l| l.strip_prefix("@@R|")).ok_or_else(|| anyhow::anyhow!("那台机器没有回应"))?;
    let f: Vec<&str> = line.splitn(3, '|').collect();
    Ok((f[0].to_string(), f.get(1).unwrap_or(&"").to_string(), f.get(2).unwrap_or(&"").trim().to_string()))
}

/// 需要用户亲手操作一次的修复，在系统终端里打开（要输密码或确认指纹）。命令只由校验过的地址和端口拼出来
pub fn fix_command(kind: &str, target: &str, port: u16) -> Option<String> {
    if !valid_target(target) {
        return None;
    }
    let host = target.rsplit('@').next().unwrap_or(target);
    match kind {
        "AUTH" => Some(format!("ssh-copy-id -p {port} {target}")),
        "HOSTKEY" => Some(format!("ssh -p {port} {target} 'echo 已确认，可以关掉这个窗口回到 ADE'")),
        "HOSTKEY_CHANGED" => Some(format!("ssh-keygen -R {host} && ssh -p {port} {target} 'echo 已确认，可以关掉这个窗口回到 ADE'")),
        _ => None,
    }
}

/// 第一次连：确认免密登录能用，顺便拿到家目录
pub fn probe(target: &str, port: u16) -> anyhow::Result<String> {
    if !valid_target(target) {
        anyhow::bail!("FORMAT|地址格式不对，写成 用户名@IP，比如 me@192.168.1.20");
    }
    let h = Host { id: String::new(), name: String::new(), target: target.into(), port, home: String::new() };
    let home = ssh_run(&h, "print -r -- \"@@HOME|$HOME\"")?;
    home.lines()
        .find_map(|l| l.strip_prefix("@@HOME|"))
        .map(|s| s.trim().to_string())
        .filter(|s| s.starts_with('/'))
        .ok_or_else(|| anyhow::anyhow!("SHELL|连上了，但那台机器没有返回家目录（登录 shell 可能不是 zsh）"))
}

/// 在远程机器上查模型：怎么启动、版本、实际生效的代理（把函数最后那句换成 env 跑一遍看）、代理通不通
pub fn detect_remote(h: &Host) -> anyhow::Result<Vec<LocalModel>> {
    let mut models = discover_remote(h)?;
    verify(&mut models, Some(h), &|_| {});
    Ok(models)
}

pub fn discover_remote(h: &Host) -> anyhow::Result<Vec<LocalModel>> {
    let names: Vec<&str> = CLIS.iter().map(|c| c.0).collect();
    let script = format!(
        r#"for c in {}; do
  w=$(whence -w $c 2>/dev/null | awk '{{print $2}}'); p=$(whence -p $c 2>/dev/null)
  v=""; [ -n "$p" ] && v=$(perl -e 'alarm 5; exec @ARGV' "$p" --version 2>/dev/null | head -1)
  px=""; pre=""; from=""
  if [ "$w" = function ]; then
    body=$(functions $c)
    pre=$(print -r -- "$body" | grep -E '\|\| (return|exit)' | head -1 | sed -E 's/\|\|.*//; s/^[[:space:]]+//')
    px=$(print -r -- "$body" | grep -oiE 'https_proxy=[^ ;"]+' | head -1 | cut -d= -f2-); [ -n "$px" ] && from=".zshrc 里的 $c 函数"
    if [ -z "$px" ]; then
      f=$(print -r -- "$body" | grep -E '^[[:space:]]*(\.|source) ' | head -1 | awk '{{print $2}}' | tr -d '"'); f=${{f/\$HOME/$HOME}}; f=${{f/#\~/$HOME}}
      [ -r "$f" ] && px=$(grep -iE '^(export )?https_proxy=' "$f" | head -1 | cut -d= -f2- | tr -d "\"'") && from=${{f/#$HOME/~}}
    fi
  fi
  if [ -z "$px" ] && [ $c = claude ] && [ -r ~/.claude/settings.json ]; then
    px=$(grep -oiE '"https_proxy" *: *"[^"]+"' ~/.claude/settings.json | head -1 | sed -E 's/.*: *"//; s/"$//'); [ -n "$px" ] && from="~/.claude/settings.json"
  fi
  [ -z "$px" ] && px=${{HTTPS_PROXY:-$https_proxy}} && [ -n "$px" ] && from="终端环境变量"
  ok=""; hp=${{px#*://}}; hp=${{hp#*@}}; hp=${{hp%%/*}}
  if [ -n "$hp" ]; then nc -z -G 2 ${{hp%:*}} ${{hp##*:}} >/dev/null 2>&1 && ok=1 || ok=0; fi
  url=""; reach=""
  if [ -n "$w" ] && [ "$w" != none ]; then
    case $c in {cases} esac
    [ $c = claude ] && [ -n "$ANTHROPIC_BASE_URL" ] && url=$ANTHROPIC_BASE_URL
    [ $c = claude ] && [ -r ~/.claude/settings.json ] && b=$(grep -oE '"ANTHROPIC_BASE_URL" *: *"[^"]+"' ~/.claude/settings.json | head -1 | sed -E 's/.*: *"//; s/"$//; s#\\/#/#g') && [ -n "$b" ] && url=$b
    if [ -n "$px" ]; then code=$(curl -s -o /dev/null -m 8 -w '%{{http_code}}' --proxy "$px" "$url"); else code=$(curl -s -o /dev/null -m 8 -w '%{{http_code}}' --noproxy '*' "$url"); fi
    [ -n "${{code#000}}" ] && reach=1 || reach=0
  fi
  print -r -- "@@$c|$w|$p|$v|$px|$ok|$pre|$from|$url|$reach"
done"#,
        names.join(" "),
        cases = CLIS.iter().map(|c| format!("{}) url={};; ", c.0, endpoint(c.0))).collect::<String>()
    );
    let out = ssh_run(h, &script)?;
    let mut models = parse_remote(h, &out);
    fill_variants(&mut models, Some(h));
    Ok(models)
}

fn parse_remote(h: &Host, out: &str) -> Vec<LocalModel> {
    let home = &h.home;
    let short = |p: &str| if !home.is_empty() && p.starts_with(home.as_str()) { format!("~{}", &p[home.len()..]) } else { p.to_string() };
    out.lines()
        .filter_map(|l| l.strip_prefix("@@"))
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(10, '|').collect();
            let (cli, kind) = (*f.first()?, f.get(1).copied().filter(|k| !k.is_empty()).unwrap_or("none"));
            if kind == "none" {
                return None;
            }
            let field = |i: usize| f.get(i).map(|s| s.trim()).filter(|s| !s.is_empty());
            let version = field(3).map(|v| v.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit())).unwrap_or(v).to_string());
            Some(LocalModel {
                id: format!("{cli}@{}", h.id),
                name: display_name(cli),
                kind: kind.into(),
                path: field(2).map(short),
                version,
                launch: if kind == "function" { ".zshrc 里的函数".into() } else { "直接运行".into() },
                proxy: field(4).map(mask_proxy),
                proxy_from: field(4).and(field(7)).map(short),
                proxy_ok: field(5).map(|s| s == "1"),
                reach_ok: field(9).map(|s| s == "1"),
                endpoint: field(8).map(|u| u.split("://").nth(1).unwrap_or(u).trim_end_matches('/').to_string()),
                precheck: field(6).map(short),
                host: Some(h.id.clone()),
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(test)]
mod agy_default_tests {
    use super::*;
    #[test]
    fn reads_agy_default_model_and_effort() {
        let vs = vec![Variant { id: "gemini-4-neon".into(), name: "Gemini 4 Neon".into(), efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()], ..Default::default() }];
        assert_eq!(agy_default_of("Gemini 4 Neon (High)", &vs), Some(("gemini-4-neon".into(), "high".into())));
        assert_eq!(agy_default_of("Gemini 4 Neon (XHigh)", &vs), Some(("gemini-4-neon".into(), "xhigh".into())));
        assert_eq!(agy_default_of("Orchestrator (Neon)", &vs), None);
    }
}
