//! 用量里的「GitHub 提交」：最近 30 天你提交了几次、改了多少行。
//! 用这台电脑上 gh 的登录直接问 GitHub，ADE 不存凭证；读到的提交记在 run/github.json，之后只看有新推送的仓库。
//! 数得粗略：每个仓库看最近更新的 20 个分支，合并提交不算；同一次改动被搬到别的分支只算一次。
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use yade_core::now_ms;
use yade_core::tokens::day_of;

const DAY: i64 = 86_400_000;
const KEEP: i64 = 30 * DAY;
const EVERY: i64 = 10 * 60_000;
/// 一次问几个仓库、几次提交的行数：再多 GitHub 会超时
const REPOS: usize = 5;
const LINES: usize = 40;
const WORKERS: usize = 4;

#[derive(Serialize, Deserialize, Clone, Default)]
struct Commit {
    at: i64,
    repo: String,
    /// 改了多少行；还没问到是 None
    lines: Option<(i64, i64)>,
    /// 提交说明的第一行；老记录里没有
    #[serde(default)]
    title: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct Book {
    id: String,
    login: String,
    at: i64,
    /// 仓库 → 读到哪次推送为止
    seen: HashMap<String, String>,
    /// 提交说明补过没有：老记录没存，要把各仓库再读一遍
    #[serde(default)]
    titled: bool,
    commits: HashMap<String, Commit>,
}

static BOOK: Mutex<Option<Book>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
/// 上次没读成：什么时候、为什么
static BAD: Mutex<Option<(i64, String)>> = Mutex::new(None);

fn file() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/github.json")
}

fn load() -> Book {
    BOOK.lock().unwrap().get_or_insert_with(|| std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()).clone()
}

fn save(b: &Book) {
    let tmp = file().with_extension("part");
    if serde_json::to_vec(b).is_ok_and(|v| std::fs::write(&tmp, v).is_ok()) {
        let _ = std::fs::rename(&tmp, file());
    }
    *BOOK.lock().unwrap() = Some(b.clone());
}

/// 手上有的马上给；十分钟没读过就在后台再读一次。没装 gh 就是空的
pub fn stats(tz_ms: i64) -> Value {
    let Some(gh) = yade_core::catalog::which("gh") else { return Value::Null };
    let (b, now) = (load(), now_ms());
    let bad = BAD.lock().unwrap().clone();
    let last = bad.as_ref().map_or(b.at, |x| x.0.max(b.at));
    if now - last > EVERY && !BUSY.swap(true, Ordering::SeqCst) {
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(|| refresh(&gh)).unwrap_or_else(|_| Err("读取时出错了".into()));
            *BAD.lock().unwrap() = r.err().map(|e| (now_ms(), e));
            BUSY.store(false, Ordering::SeqCst);
        });
    }
    let mut v = summary(&b, now, tz_ms);
    v["busy"] = BUSY.load(Ordering::SeqCst).into();
    v["err"] = bad.map(|x| x.1).into();
    v
}

#[derive(Default, Clone, Copy, Serialize)]
struct Sum {
    commits: i64,
    add: i64,
    del: i64,
}

impl Sum {
    fn put(&mut self, (add, del): (i64, i64)) {
        *self = Sum { commits: self.commits + 1, add: self.add + add, del: self.del + del };
    }
}

/// 同一次改动搬到了别的分支：编号变了，写的时间和行数不变，只留一个
fn once<'a>(l: impl Iterator<Item = (&'a String, &'a Commit)>) -> impl Iterator<Item = (&'a String, &'a Commit)> {
    let mut same = HashSet::new();
    l.filter(move |(_, c)| c.lines.is_none_or(|n| same.insert((&c.repo, c.at, n))))
}

/// 某个仓库最近几天的每次提交，新的在前
pub fn commits(repo: &str, days: i64, tz_ms: i64) -> Value {
    let b = load();
    let from = day_of(now_ms(), tz_ms) - days;
    let mut l: Vec<_> = b.commits.iter().filter(|(_, c)| c.repo == repo && day_of(c.at, tz_ms) > from).collect();
    l.sort_by_key(|(oid, c)| (-c.at, *oid));
    once(l.into_iter()).map(|(oid, c)| json!({"oid": oid, "at": c.at, "title": c.title, "lines": c.lines})).collect()
}

fn summary(b: &Book, now: i64, tz_ms: i64) -> Value {
    let today = day_of(now, tz_ms);
    let mut total = [Sum::default(); 3];
    let mut repos: HashMap<&str, [Sum; 3]> = HashMap::new();
    // 画图用：30 天每天的、今天每小时的、周一到周日每个钟点提交了几次（近 14 天 / 30 天）
    let (mut by_day, mut by_hour) = ([Sum::default(); 30], [Sum::default(); 24]);
    let mut punch = [[[0i64; 24]; 7]; 2];
    for (_, c) in once(b.commits.iter()) {
        let lines = c.lines.unwrap_or_default();
        let day = day_of(c.at, tz_ms);
        let hour = (c.at + tz_ms).rem_euclid(DAY) as usize / 3_600_000;
        if let Some(d) = usize::try_from(today - day).ok().filter(|d| *d < by_day.len()) {
            by_day[29 - d].put(lines);
            if d == 0 {
                by_hour[hour].put(lines);
            }
            // 1970-01-01 是周四
            let week = (day + 3).rem_euclid(7) as usize;
            punch[1][week][hour] += 1;
            punch[0][week][hour] += i64::from(d < 14);
        }
        for (i, days) in [1, 14, 30].into_iter().enumerate() {
            if day > today - days {
                for s in [&mut total[i], &mut repos.entry(&c.repo).or_default()[i]] {
                    s.put(lines);
                }
            }
        }
    }
    let span = |s: [Sum; 3]| json!({"today": s[0], "d14": s[1], "all": s[2]});
    let mut list: Vec<_> = repos.into_iter().collect();
    list.sort_by_key(|(n, s)| (-s[2].commits, *n));
    let start = today * DAY - tz_ms;
    let at = |l: &[Sum], from: i64, step: i64| l.iter().enumerate().map(|(i, s)| json!([from + i as i64 * step, s])).collect::<Vec<_>>();
    json!({"days": at(&by_day, start - 29 * DAY, DAY), "hours": at(&by_hour, start, 3_600_000), "punch": {"d14": punch[0], "all": punch[1]},
        "login": b.login, "at": b.at, "total": span(total), "repos": list.into_iter().map(|(n, s)| json!([n, span(s)])).collect::<Vec<_>>()})
}

/// 走哪条线连 GitHub：上次通的先用
static ROUTE: Mutex<Option<(&'static str, Option<String>)>> = Mutex::new(None);

fn run(gh: &str, route: &(&'static str, Option<String>), query: &str) -> Result<Value, String> {
    #[cfg(test)]
    tests::ASKED.fetch_add(1, Ordering::SeqCst);
    // 一分钟没回就算没连上
    let mut c = Command::new("/usr/bin/perl");
    c.args(["-e", "alarm 60; exec @ARGV"]);
    if route.0 == "shell" {
        c.args(["/bin/zsh", "-l", "-i", "-c", r#"exec "$@""#, "gh", gh]);
    } else {
        c.arg(gh);
        for k in ["http_proxy", "https_proxy", "HTTPS_PROXY", "HTTP_PROXY", "all_proxy", "ALL_PROXY"] {
            c.env_remove(k);
        }
        if let Some(p) = &route.1 {
            c.env("HTTPS_PROXY", p);
        }
    }
    let o = c.args(["api", "graphql", "-f", &format!("query={query}")]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_slice(&o.stdout).unwrap_or_default();
    // 个别仓库没权限时 GitHub 会报错，但别的照样给
    if v["data"].is_object() {
        return Ok(v["data"].clone());
    }
    let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
    Err(if e.contains("gh auth login") || e.contains("Authenticated requests get") { "login".into() } else if e.is_empty() { "GitHub 没有返回内容".into() } else { e.chars().take(160).collect() })
}

/// 第一次问：挨条线路试，记住通的那条
fn first(gh: &str, query: &str) -> Result<Value, String> {
    let known = ROUTE.lock().unwrap().clone();
    let mut why = String::new();
    for r in known.into_iter().chain(crate::selfup::routes()) {
        match run(gh, &r, query) {
            Ok(v) => {
                *ROUTE.lock().unwrap() = Some(r);
                return Ok(v);
            }
            Err(e) if e == "login" => return Err(e),
            Err(e) => why = e,
        }
    }
    Err(why)
}

fn ask(gh: &str, query: &str) -> Result<Value, String> {
    let r = ROUTE.lock().unwrap().clone().ok_or("还没连上")?;
    run(gh, &r, query)
}

/// 几个一起问
fn each<T: Sync, R: Send>(list: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let out = Mutex::new(vec![]);
    std::thread::scope(|s| {
        for _ in 0..WORKERS.min(list.len()) {
            s.spawn(|| while let Some(x) = list.get(next.fetch_add(1, Ordering::SeqCst)) {
                let r = f(x);
                out.lock().unwrap().push(r);
            });
        }
    });
    out.into_inner().unwrap()
}

fn ms(t: &Value) -> i64 {
    t.as_str().and_then(yade_core::usage::iso_ms).unwrap_or(0)
}

struct Repo {
    id: String,
    name: String,
    pushed: String,
}

fn refresh(gh: &str) -> Result<(), String> {
    let from = now_ms() - KEEP - DAY;
    let mut b = load();
    let (me, repos) = pushed_since(gh, from)?;
    if me.0 != b.id {
        b = Book { id: me.0, login: me.1, ..Default::default() };
    }
    b.commits.retain(|_, c| c.at >= from);
    if !b.titled {
        b.seen.clear();
    }
    let new: Vec<Repo> = repos.into_iter().filter(|r| b.seen.get(&r.id) != Some(&r.pushed)).collect();
    let groups: Vec<&[Repo]> = new.chunks(REPOS).collect();
    let mut bad = None;
    for (group, r) in each(&groups, |g| (*g, commits_of(gh, g, &b.id, from))) {
        match r {
            Ok(l) => {
                for (oid, c) in l {
                    let title = c.title.clone();
                    b.commits.entry(oid).or_insert(c).title = title;
                }
                b.seen.extend(group.iter().map(|r| (r.id.clone(), r.pushed.clone())));
            }
            Err(e) => bad = Some(e),
        }
    }
    save(&b);
    // 行数：只问还不知道的，记下来以后不再问
    let ids: HashMap<&str, &str> = new.iter().map(|r| (r.name.as_str(), r.id.as_str())).collect();
    let mut todo: HashMap<&str, Vec<String>> = HashMap::new();
    for (oid, c) in b.commits.iter().filter(|(_, c)| c.lines.is_none()) {
        if let Some(id) = ids.get(c.repo.as_str()) {
            todo.entry(id).or_default().push(oid.clone());
        }
    }
    let parts: Vec<(&str, &[String])> = todo.iter().flat_map(|(id, l)| l.chunks(LINES).map(move |p| (*id, p))).collect();
    let got: Vec<_> = each(&parts, |(id, p)| lines_of(gh, id, p)).into_iter().flatten().collect();
    for (oid, n) in got {
        if let Some(c) = b.commits.get_mut(&oid) {
            c.lines = Some(n);
        }
    }
    // 行数没问全的仓库，下次再问
    let short: HashSet<&str> = b.commits.values().filter(|c| c.lines.is_none()).map(|c| c.repo.as_str()).collect();
    for r in new.iter().filter(|r| short.contains(r.name.as_str())) {
        b.seen.remove(&r.id);
    }
    b.at = now_ms();
    b.titled |= bad.is_none();
    save(&b);
    bad.map_or(Ok(()), Err)
}

/// 你能看到的仓库里，这段时间有推送的
fn pushed_since(gh: &str, from: i64) -> Result<((String, String), Vec<Repo>), String> {
    let (mut out, mut after, mut me) = (vec![], String::new(), (String::new(), String::new()));
    for page in 0..5 {
        let q = format!("query{{viewer{{id login repositories(first:100{after},affiliations:[OWNER,COLLABORATOR,ORGANIZATION_MEMBER],ownerAffiliations:[OWNER,COLLABORATOR,ORGANIZATION_MEMBER],orderBy:{{field:PUSHED_AT,direction:DESC}}){{pageInfo{{hasNextPage endCursor}} nodes{{id nameWithOwner pushedAt}}}}}}}}");
        let v = if page == 0 { first(gh, &q)? } else { ask(gh, &q)? };
        let v = &v["viewer"];
        me = (v["id"].as_str().unwrap_or_default().into(), v["login"].as_str().unwrap_or_default().into());
        let l = v["repositories"]["nodes"].as_array().cloned().unwrap_or_default();
        let n = out.len();
        out.extend(l.iter().filter(|r| ms(&r["pushedAt"]) >= from).filter_map(|r| {
            Some(Repo { id: r["id"].as_str()?.into(), name: r["nameWithOwner"].as_str()?.into(), pushed: r["pushedAt"].as_str()?.into() })
        }));
        if out.len() - n < l.len() || v["repositories"]["pageInfo"]["hasNextPage"] != true {
            break;
        }
        after = format!(",after:{}", v["repositories"]["pageInfo"]["endCursor"]);
    }
    if me.0.is_empty() { Err("GitHub 没有返回账号".into()) } else { Ok((me, out)) }
}

/// 这几个仓库各分支上你的提交（不带行数，问得快）
fn commits_of(gh: &str, repos: &[Repo], me: &str, from: i64) -> Result<Vec<(String, Commit)>, String> {
    let hist = |after: &str| format!("history(first:100{after},author:{{id:{}}},since:{}){{pageInfo{{hasNextPage endCursor}} nodes{{oid messageHeadline authoredDate parents{{totalCount}}}}}}", json!(me), json!(yade_core::usage::ms_iso(from)));
    let ids: Vec<&str> = repos.iter().map(|r| r.id.as_str()).collect();
    let v = ask(gh, &format!("query{{nodes(ids:{}){{... on Repository{{id refs(refPrefix:\"refs/heads/\",first:20,orderBy:{{field:TAG_COMMIT_DATE,direction:DESC}}){{nodes{{target{{... on Commit{{id {}}}}}}}}}}}}}}}", json!(ids), hist("")))?;
    let mut out = HashMap::new();
    for r in repos {
        let Some(node) = v["nodes"].as_array().into_iter().flatten().find(|n| n["id"] == r.id.as_str()) else { continue };
        for t in node["refs"]["nodes"].as_array().into_iter().flatten().map(|x| &x["target"]) {
            let mut h = t["history"].clone();
            // 往前翻到这一页全都见过为止：分支之间大多是重的，每个都翻到底请求会多几倍（极少数情况会少算几次，粗略统计够用）
            loop {
                let had = out.len();
                out.extend(parse(&h, &r.name));
                if h["pageInfo"]["hasNextPage"] != true || out.len() == had {
                    break;
                }
                let next = ask(gh, &format!("query{{node(id:{}){{... on Commit{{{}}}}}}}", t["id"], hist(&format!(",after:{}", h["pageInfo"]["endCursor"]))))?;
                h = next["node"]["history"].clone();
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// 合并提交不算：那些行是别处已经算过的
fn parse<'a>(h: &'a Value, repo: &'a str) -> impl Iterator<Item = (String, Commit)> + 'a {
    h["nodes"].as_array().into_iter().flatten().filter(|c| c["parents"]["totalCount"].as_i64().unwrap_or(0) < 2)
        .filter_map(move |c| Some((c["oid"].as_str()?.to_string(), Commit { at: ms(&c["authoredDate"]), repo: repo.into(), lines: None, title: c["messageHeadline"].as_str().map(Into::into) })))
}

/// 每次提交改了几行。一次问太多会超时：分两半再问
fn lines_of(gh: &str, repo: &str, oids: &[String]) -> Vec<(String, (i64, i64))> {
    let body: String = oids.iter().enumerate().map(|(i, o)| format!("c{i}:object(oid:{}){{... on Commit{{additions deletions}}}} ", json!(o))).collect();
    match ask(gh, &format!("query{{node(id:{}){{... on Repository{{{body}}}}}}}", json!(repo))) {
        Ok(v) => oids.iter().enumerate().filter_map(|(i, o)| {
            let c = &v["node"][format!("c{i}")];
            Some((o.clone(), (c["additions"].as_i64()?, c["deletions"].as_i64()?)))
        }).collect(),
        Err(_) if oids.len() > 5 => oids.chunks(oids.len().div_ceil(2)).flat_map(|p| lines_of(gh, repo, p)).collect(),
        Err(_) => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[test]
    fn counts_each_change_once_by_your_own_day() {
        let now = 1_700_000_000_000;
        let c = |at: i64, repo: &str, add| Commit { at, repo: repo.into(), lines: Some((add, 1)), title: None };
        let b = Book { commits: [("a", c(now, "x/a", 10)), ("a2", c(now, "x/a", 10)), ("b", c(now - 13 * DAY, "x/b", 5)), ("c", c(now - 14 * DAY, "x/b", 7)), ("d", c(now - 40 * DAY, "x/b", 9)),
            ("e", Commit { at: now - 5, repo: "x/a".into(), ..Default::default() }), ("e2", Commit { at: now - 5, repo: "x/a".into(), ..Default::default() })].into_iter().map(|(k, v)| (k.to_string(), v)).collect(), ..Default::default() };
        let v = summary(&b, now, 0);
        assert_eq!(v["total"], json!({"today": {"commits": 3, "add": 10, "del": 1}, "d14": {"commits": 4, "add": 15, "del": 2}, "all": {"commits": 5, "add": 22, "del": 3}}));
        assert_eq!(v["repos"][0][0], "x/a");
        // 画图的跟合计对得上；2023-11-14 22:13 UTC 是周二
        let sum = |k: &str| v[k].as_array().unwrap().iter().map(|x| x[1]["commits"].as_i64().unwrap()).sum::<i64>();
        assert_eq!((sum("days"), sum("hours"), v["days"].as_array().unwrap().len()), (5, 3, 30));
        assert_eq!((&v["days"][29][0], &v["days"][29][1]["commits"], &v["days"][16][1]["add"]), (&json!(1_699_920_000_000i64), &json!(3), &json!(5)));
        assert_eq!((&v["hours"][22][1]["commits"], &v["punch"]["d14"][1][22], &v["punch"]["all"][1][22]), (&json!(3), &json!(3), &json!(4)));
        // 东八区已经是第二天早上 6 点
        let v = summary(&b, now, 8 * 3_600_000);
        assert_eq!((&v["hours"][6][1]["commits"], &v["punch"]["all"][2][6]), (&json!(3), &json!(4)));
    }

    #[test]
    fn old_records_still_open_and_ask_for_titles() {
        let b: Book = serde_json::from_value(json!({"id": "1", "login": "x", "at": 1, "seen": {"r": "t"}, "commits": {"a": {"at": 1, "repo": "x/a", "lines": [1, 2]}}})).unwrap();
        assert!(!b.titled && b.commits["a"].title.is_none());
        let h = json!({"nodes": [{"oid": "1", "messageHeadline": "Fix <b>", "authoredDate": "2026-01-02T03:04:05Z", "parents": {"totalCount": 1}}]});
        assert_eq!(parse(&h, "x/a").next().unwrap().1.title.as_deref(), Some("Fix <b>"));
    }

    #[test]
    fn merges_are_left_out() {
        let h = json!({"nodes": [{"oid": "1", "authoredDate": "2026-01-02T03:04:05Z", "parents": {"totalCount": 1}}, {"oid": "2", "authoredDate": "2026-01-02T03:04:05Z", "parents": {"totalCount": 2}}]});
        let l: Vec<_> = parse(&h, "x/a").collect();
        assert_eq!((l.len(), l[0].0.as_str(), l[0].1.at), (1, "1", 1_767_323_045_000));
    }

    /// 真的问一遍 GitHub（要本机 gh 登录着）：HOME 指到临时目录、GH_CONFIG_DIR 指到真的 gh 设置再跑
    #[test]
    #[ignore]
    fn real_refresh() {
        let gh = yade_core::catalog::which("gh").unwrap();
        for _ in 0..2 {
            let t = std::time::Instant::now();
            println!("{:?} {:?} 问了 {} 次", refresh(&gh), t.elapsed(), ASKED.swap(0, Ordering::SeqCst));
            let b = load();
            let v = summary(&b, now_ms(), 8 * 3_600_000);
            println!("{} 次提交，{} 次没有行数，{}，{} 个仓库", b.commits.len(), b.commits.values().filter(|c| c.lines.is_none()).count(), v["total"], v["repos"].as_array().unwrap().len());
        }
    }
}
