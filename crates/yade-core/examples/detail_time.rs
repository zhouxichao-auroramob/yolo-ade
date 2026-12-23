//! 量打开一个任务要多久：cargo run --release --example detail_time [条数]
use std::time::Instant;
fn main() {
    let n: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(60);
    let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
    let sc = yade_core::sessions::Scanner::default();
    let t = Instant::now();
    let ov = sc.overview(&store);
    let cold = t.elapsed();
    let t = Instant::now();
    sc.overview(&store);
    println!("overview cold {cold:?} warm {:?}", t.elapsed());
    let mut v: Vec<_> = ov.conversations.iter().filter(|c| c.host.is_none()).filter_map(|c| Some((sc.record_of(&store, &c.id)?.metadata().ok()?.len(), c))).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    for (len, c) in v.iter().take(14) {
        let t = Instant::now();
        let Some(d) = sc.detail_n(&store, &c.id, n) else { continue };
        let a = t.elapsed();
        let t = Instant::now();
        sc.detail_n(&store, &c.id, n);
        let b = t.elapsed();
        let j = serde_json::to_string(&d.messages).unwrap().len();
        let ran: usize = d.messages.iter().map(|m| serde_json::to_string(&m.ran).unwrap().len()).sum();
        // 手机上连着的几条回复并成一块：最大的一块有几条、多少字
        let (mut big, mut run) = ((0, 0), (0, 0));
        for m in &d.messages {
            run = if m.role == "assistant" { (run.0 + 1, run.1 + m.text.len()) } else { (0, 0) };
            big = big.max(run);
        }
        if let Ok(dir) = std::env::var("DUMP") {
            std::fs::write(format!("{dir}/{}.json", &c.id[..8]), serde_json::to_string(&serde_json::json!({"messages": d.messages})).unwrap()).unwrap();
        }
        print!("block {:>2} msgs {:>3}KB | ", big.0, big.1 >> 10);
        println!("{:>6}MB {:6} first {:>8.1?} again {:>8.1?} msgs {} json {}KB (steps {}KB)", len >> 20, c.cli, a, b, d.messages.len(), j >> 10, ran >> 10);
    }
}
