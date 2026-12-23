//! 把最近动过的任务的对话存成 JSON（排查页面显示用）：cargo run --release --example detail_dump <目录> [几个] [条数]
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (n, lim) = (a.get(2).and_then(|x| x.parse().ok()).unwrap_or(40), a.get(3).and_then(|x| x.parse().ok()).unwrap_or(200));
    let store = yade_core::store::Store::open(yade_core::store::default_path()).unwrap();
    let sc = yade_core::sessions::Scanner::default();
    let mut v = sc.overview(&store).conversations;
    v.retain(|c| c.host.is_none());
    v.sort_by_key(|c| std::cmp::Reverse(c.last_at));
    for c in v.iter().take(n) {
        if let Some(d) = sc.detail_n(&store, &c.id, lim) {
            std::fs::write(format!("{}/{}.json", a[1], c.id), serde_json::to_string(&d).unwrap()).unwrap();
        }
    }
}
