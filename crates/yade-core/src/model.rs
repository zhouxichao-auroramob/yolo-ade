use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: String,
    /// 在哪台远程机器上（机器 id）；本机为空
    pub host: Option<String>,
    /// 关联目录（显示用，~ 开头）
    pub dirs: Vec<String>,
    pub name: String,
    pub path: String,
    pub path_display: String,
    /// run / idle / done（最近有没有在跑的对话）
    pub status: String,
    pub live: usize,
    pub conversations: usize,
    pub feishu: usize,
    #[serde(default)]
    pub added_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Conversation {
    pub id: String,
    /// 归到哪个已添加的项目（项目目录）
    pub project: String,
    /// 会话实际的工作目录，可能是项目的子目录
    pub cwd: String,
    pub title: String,
    /// Claude Code 给会话起的名字，如 yolo-ade-8f
    pub name: Option<String>,
    /// busy 进行中 / idle 空闲 / ended 已结束
    pub status: String,
    pub live: bool,
    pub last_at: i64,
    /// 建任务的时间（子任务按派出去的先后排，不跟着动静跳）
    #[serde(default)]
    pub created_at: i64,
    /// 主 agent 派出的「人」（这个角色的负责人），不是帮手
    #[serde(default)]
    pub lead: bool,
    /// 要用户本人处理的事（在等确认、要登录授权），没有就是 None
    #[serde(default)]
    pub attention: Option<String>,
    /// 状态那几个字换成更具体的一句（接待：正在处理谁的消息 / 在等消息 / 为什么停了）
    #[serde(default)]
    pub note: Option<String>,
    /// 接待最近收到的那条：「谁：说了什么」
    #[serde(default)]
    pub brief: Option<String>,
    /// 现在在做什么 / 做完了是什么结果，小模型写的一句
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doing: Option<String>,
    /// 它在后台跑着的命令（模型那一轮已经说完了，命令还在跑）
    #[serde(default)]
    pub jobs: Vec<Job>,
    /// CLI 自己开的子代理（Claude 的 Agent、Codex 的子线程、agy 的 invoke_subagent），只读显示
    #[serde(default)]
    pub subs: Vec<crate::subagents::SubAgent>,
    pub tags: Vec<String>,
    /// 这个会话挂着飞书分身监听时，分身里显示的名字
    pub feishu: Option<String>,
    /// bot-listen 在后台替这个会话处理飞书消息的次数（最近 7 天）
    pub background_runs: usize,
    /// 是不是在 ADE 的内置终端里启动的（可以直接在 ADE 里交互）
    pub terminal: bool,
    /// 用的哪个模型 CLI
    pub cli: String,
    /// 在哪台远程机器上跑；本机为空
    pub host: Option<String>,
    /// 协调者派出来的子任务：上级任务 id
    pub parent: Option<String>,
    /// 角色；协调者是「协调」
    pub role: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub archived: bool,
    /// 子任务交回了 / 在问主 agent：{kind: done|ask, text, at}
    pub report: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub cmd: String,
    /// 已经跑了多少秒
    pub secs: i64,
    /// 最上面那个进程，点「停掉」时从它往下整串结束
    pub pid: u32,
    /// 它开的本地服务（在等连接的数据库、网页服务）：一直开着是正常的，不算卡住
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub service: bool,
    /// 在等另一家模型看（ade call）：写是哪家。空 = 普通命令
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub who: String,
    /// 开它的终端已经不在了（ADE 重启前开的）：现在这一轮等的不是它
    #[serde(skip)]
    pub orphan: bool,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, Default)]
pub struct BackgroundRun {
    pub id: String,
    pub at: i64,
    /// 这次处理最后说了什么
    pub said: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Message {
    /// user / assistant；compact 是上下文压缩的那一处（页面画分隔线）
    pub role: String,
    pub text: String,
    pub at: i64,
    /// 不是用户说的、是别处发进来的（role 是 relayed）：另一个 ADE 任务的 id；session = 别的会话；ade = ADE 自动发的
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// 说完这句以后做的步骤（运行了什么命令、读写了什么）：页面在这句下面收成一行，点开看
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ran: Vec<Step>,
    /// 开了翻译：text 是翻译后给人看的（用户的话是他自己打的那句），这里是对话里真正的原文
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    /// 正在翻译，翻好了页面会再来取
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub trwait: bool,
    /// 这句是语音说的（或者有一部分是）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub voice: bool,
    /// 回复里的组件（```ade 代码块），按出现的顺序
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ade: Vec<crate::blocks::Block>,
}

impl Message {
    /// 发进输入框、让它开始干活的一句：用户说的，或者别处发来的
    pub fn is_input(&self) -> bool {
        self.role == "user" || self.from.is_some()
    }
}

/// 这一轮里的一步：做了什么、几点开始（页面算每步用了多久）
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Step {
    pub text: String,
    pub at: i64,
    /// 运行的原命令（text 里是它自己写的说明时才有）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
    /// 几点做完的；还没有结果是 None——同时发几步时，先发的可能还在跑，不能拿「最后一步」当正在做的
    pub done: Option<i64>,
    /// 命令输出的开头几行；没成的是报错
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// 命令被 Claude 的自动权限检查拦下、没跑：页面给「!」让用户自己跑（原命令按 id 去记录里取）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub denied: bool,
    /// 这一步改了的文件；改动内容点开时按 id 去记录里取
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<crate::edits::Edited>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 这一段步骤的一句话总结，放在这段的第一步上
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sum: Option<String>,
}

/// 眼下在做的那一步：最近发的、还没出结果的；都有结果了就是最后一步
pub fn doing_now(steps: &[Step]) -> Option<&Step> {
    steps.iter().rev().find(|s| s.done.is_none()).or(steps.last())
}

/// 最近的步骤写成页面顶上那几句
pub(crate) fn activity_of(steps: &[Step], said: Option<String>) -> Activity {
    let now = doing_now(steps);
    Activity {
        doing: now.map(|s| s.text.clone()),
        said,
        recent: steps.iter().rev().filter(|s| now.is_none_or(|n| !std::ptr::eq(*s, n))).take(4).map(|s| s.text.clone()).collect(),
    }
}

/// 被自动权限检查拦下的一步，输出写成这句开头
pub(crate) const DENIED: &str = "被 Claude 的自动权限检查拦下了，没有执行";

/// 命令原文：太长的只留开头（heredoc 里整份文件的那种）
pub(crate) fn clip_cmd(c: &str) -> Option<String> {
    let c = c.trim();
    let short: String = c.chars().take(800).collect();
    (!c.is_empty()).then(|| if short.len() < c.len() { short + "…" } else { short })
}

/// 输出：终端里也只露开头几行；没成的多留一点，看得出为什么
pub(crate) fn clip_out(t: &str, failed: bool) -> Option<String> {
    let t = crate::transcript::strip_esc(t.trim_matches(['\n', ' ']));
    let (lines, chars) = if failed { (12, 800) } else { (4, 300) };
    let mut short: String = t.lines().take(lines).collect::<Vec<_>>().join("\n").chars().take(chars).collect();
    if short.trim().is_empty() {
        return None;
    }
    if short.len() < t.len() {
        short.push('…');
    }
    Some(short)
}

/// 读记录时把步骤挂到它前面那句话下面，结果来了再记上几点做完
#[derive(Default)]
pub(crate) struct Ran {
    pub steps: Vec<Step>,
    ids: std::collections::HashMap<String, (Option<(usize, usize)>, usize)>,
}

impl Ran {
    pub fn add(&mut self, messages: &mut [Message], id: &str, step: Step) {
        let n = messages.len();
        let spot = messages.last_mut().map(|m| {
            m.ran.push(step.clone());
            (n - 1, m.ran.len() - 1)
        });
        self.steps.push(step);
        if !id.is_empty() {
            self.ids.insert(id.to_string(), (spot, self.steps.len() - 1));
        }
    }
    pub fn finish(&mut self, messages: &mut [Message], id: &str, at: i64) {
        self.finish_with(messages, id, at, "", false);
    }
    /// 有结果了：命令留输出的开头，别的步骤（读文件、搜索…）只在没成时留
    pub fn finish_with(&mut self, messages: &mut [Message], id: &str, at: i64, out: &str, failed: bool) {
        let Some((spot, i)) = self.ids.remove(id) else { return };
        let set = |s: &mut Step| {
            s.done = Some(at);
            s.failed = failed;
            if failed && out.starts_with(DENIED) && s.text.starts_with("运行") {
                s.denied = true;
                s.id = Some(id.to_string());
            }
            if failed && s.out.is_none() && s.text == "修改文件" {
                s.files.clear();
            }
            if failed || s.text.starts_with("运行 ") {
                s.out = clip_out(out, failed);
            }
        };
        self.steps.get_mut(i).map(set);
        spot.and_then(|(m, k)| messages.get_mut(m)?.ran.get_mut(k)).map(set);
    }
    /// 这一步改了哪些文件（在 finish 之前调）
    pub fn edited(&mut self, messages: &mut [Message], id: &str, files: Vec<crate::edits::Edited>) {
        let Some(&(spot, i)) = self.ids.get(id).filter(|_| !files.is_empty()) else { return };
        let set = |s: &mut Step| {
            s.files = files.clone();
            s.id = Some(id.to_string());
        };
        self.steps.get_mut(i).map(set);
        spot.and_then(|(m, k)| messages.get_mut(m)?.ran.get_mut(k)).map(set);
    }
    /// 你又说了一句：之前没等到结果的步骤（重开打断的）不会再有结果了
    pub fn new_turn(&mut self, messages: &mut [Message], at: i64) {
        for id in self.ids.keys().cloned().collect::<Vec<_>>() {
            self.finish(messages, &id, at);
        }
        self.steps.clear();
    }
}

/// 最后一句用户的话之后：几点开始的、做过哪些步骤
#[derive(Debug, Clone, Serialize, PartialEq, Default)]
pub struct Turn {
    pub started: Option<i64>,
    /// 这一轮做完的时间（没做完是 None）
    pub ended: Option<i64>,
    pub steps: Vec<Step>,
}

impl Turn {
    /// 做完停了一阵，又自己接着干（后台命令跑完把它叫醒）：中间停着的不算在用时里，开始时间往后挪这么多
    pub(crate) fn resume(&mut self, at: i64) {
        if let Some(e) = self.ended.take() {
            self.started = self.started.map(|s| s + (at - e).max(0));
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Activity {
    /// 最近一次工具调用，如「运行 npm test」
    pub doing: Option<String>,
    /// 最近一段助手回复的最后一两句
    pub said: Option<String>,
    pub recent: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConversationDetail {
    pub conversation: Conversation,
    pub messages: Vec<Message>,
    pub activity: Activity,
    pub model: Option<String>,
    pub background: Vec<BackgroundRun>,
    /// 当前会话占了多少上下文（读不到就没有）
    pub context: Option<ContextUse>,
    /// 只读了末尾一段（条数到了上限）：更早还有，页面上给个「往前看」
    pub more: bool,
    /// CLI 自己换了型号，现在还没换回来（设置里记的还是原来那个）
    pub swap: Option<ModelSwap>,
    /// 同一件事提了几次还没说清：告诉用户这一行管它叫什么
    pub nudge: Option<Nudge>,
}

/// 用户反复提、一直没说清要改成什么样的那件事
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Nudge {
    pub about: String,
    pub times: u64,
    /// 行家的叫法，和它是什么
    pub term: String,
    pub what: String,
    /// 看到他几点说的那句为止
    pub at: i64,
}

/// CLI 自己换的型号：安全检查拦下来以后，改由另一个型号接着答
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModelSwap {
    pub from: String,
    pub to: String,
    pub at: i64,
    /// 这一轮停下来 ADE 会自动换回去（反复被拦就不再自动换，等用户决定）
    pub auto: bool,
}

/// 上下文用量：最后一次调模型送进去的 token 数 / 模型上限
#[derive(Debug, Clone, Copy, Serialize)]
pub struct ContextUse {
    pub used: u64,
    pub window: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cli {
    pub id: String,
    pub name: String,
    pub path: Option<String>,
    pub installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// claude / codex
    pub source: String,
    /// 技能目录（里面有 SKILL.md）
    #[serde(default)]
    pub dir: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Role {
    pub name: String,
    pub duty: String,
    /// 用哪些模型，有先后：开任务时用第一个装了、而且能用的
    pub models: Vec<ModelSpec>,
    /// 角色的详细说明，开任务时放在问题前面
    pub prompt: String,
    /// 存在 ~/.yolo/ade/roles/<名字>.md；内置但没改过的为 None
    pub file: Option<String>,
    pub builtin: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Catalog {
    pub clis: Vec<Cli>,
    pub skills: Vec<Skill>,
    pub roles: Vec<Role>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub projects: Vec<Project>,
    pub conversations: Vec<Conversation>,
    pub generated_at: i64,
}

/// 一个具体的「用法」：哪个 CLI、哪个型号、什么档位、在哪台机器上。型号、档位、机器不填就用默认
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(from = "SpecRepr")]
pub struct ModelSpec {
    pub cli: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl ModelSpec {
    pub fn cli(cli: &str) -> Self {
        ModelSpec { cli: cli.into(), ..Default::default() }
    }
}

/// 老数据里只存了 CLI 名字（"claude"），也认
#[derive(Deserialize)]
#[serde(untagged)]
enum SpecRepr {
    Name(String),
    Full { cli: String, #[serde(default)] model: Option<String>, #[serde(default)] effort: Option<String>, #[serde(default)] host: Option<String> },
}

impl From<SpecRepr> for ModelSpec {
    fn from(r: SpecRepr) -> Self {
        match r {
            SpecRepr::Name(cli) => ModelSpec::cli(&cli),
            SpecRepr::Full { cli, model, effort, host } => ModelSpec { cli, model, effort, host },
        }
    }
}
