//! 量 ADE 刚打开那一阵各步要多久（拿本机真实数据）：cargo run --release --example start_time
use std::time::Instant;
fn main() {
    let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
    let sc = yade_core::sessions::Scanner::default();
    let ms = |i: Instant| i.elapsed().as_millis();
    let i = Instant::now(); let ov = sc.overview(&store); println!("任务列表 首次 {} ms", ms(i));
    let i = Instant::now(); sc.overview(&store); println!("任务列表 再次 {} ms", ms(i));
    let now = yade_core::now_ms();
    let mut by: std::collections::BTreeMap<&str, (u128, u128, u128, u64, Vec<(u128, u64, String)>)> = Default::default();
    for c in ov.conversations.iter().filter(|c| c.host.is_none()) {
        let Some(p) = sc.record_of(&store, &c.id) else { continue };
        let len = p.metadata().map_or(0, |m| m.len());
        let e = by.entry(match c.cli.as_str() { "claude" => "claude", "codex" => "codex", _ => "agy" }).or_default();
        let i = Instant::now(); if c.cli == "agy" { yade_core::agy_log::usage(&p, 0); } else { yade_core::tokens::of_file(&p, c.cli == "codex", 0); } let a = ms(i);
        let i = Instant::now(); yade_core::subagents::of(&c.cli, &p, now); let b = ms(i);
        let i = Instant::now(); sc.detail_n(&store, &c.id, 60); let d = ms(i);
        e.0 += a; e.1 += b; e.2 += d; e.3 += len; e.4.push((a.max(b).max(d), len >> 20, format!("用量 {a} 子代理 {b} 打开 {d} {}", &c.id[..8])));
    }
    // Gemini 自己开的子代理：和以前整份读出来的对照
    let (mut n, mut t, mut again, mut show) = (0, 0, 0, vec![]);
    for c in ov.conversations.iter().filter(|c| c.cli == "agy" && c.host.is_none()) {
        let Some(p) = yade_core::agy_log::known(&c.id) else { continue };
        let i = Instant::now(); let v = yade_core::subagents::agy(&p, now); t += i.elapsed().as_micros(); n += 1;
        let i = Instant::now(); yade_core::subagents::agy(&p, now); again += i.elapsed().as_micros();
        show.push(format!("{} {}", &c.id[..8], v.iter().map(|x| format!("{}/{}/{}", x.id.rsplit('/').next().unwrap(), x.name, x.kind)).collect::<Vec<_>>().join(",")));
    }
    println!("Gemini 子代理 {n} 个会话 首次 {} ms 再次 {} ms", t / 1000, again / 1000);
    if let Ok(f) = std::env::var("OUT") { std::fs::write(f, show.join("\n")).unwrap(); }
    for (k, mut e) in by { e.4.sort(); e.4.reverse(); println!("{k}: {} MB，用量 {} ms，子代理 {} ms，打开 {} ms", e.3 >> 20, e.0, e.1, e.2); for x in e.4.iter().take(5) { println!("   {} MB {}", x.1, x.2); } }
}
