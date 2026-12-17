//! 打印本机发现结果：cargo run -p yade-core --example dump [会话 id]
use yade_core::{catalog, sessions::Scanner, store::Store};

fn main() {
    let store = Store::in_memory().unwrap();
    let scanner = Scanner::default();
    let t = std::time::Instant::now();
    let ov = scanner.overview(&store);
    let first = t.elapsed();
    let t = std::time::Instant::now();
    let _ = scanner.overview(&store);
    eprintln!("overview: first {:?}, cached {:?}", first, t.elapsed());
    match std::env::args().nth(1) {
        Some(id) => println!("{}", serde_json::to_string_pretty(&scanner.detail(&store, &id)).unwrap()),
        None => {
            for p in &ov.projects {
                println!("{} | {} | {} 个对话，{} 个在跑，{} 个挂飞书", p.name, p.path_display, p.conversations, p.live, p.feishu);
            }
            for c in ov.conversations.iter().filter(|c| c.live) {
                println!("  [{}] {} | {} | {:?} | 后台处理 {} 次", c.status, c.title, c.name.clone().unwrap_or_default(), c.feishu, c.background_runs);
            }
            let cat = catalog::catalog();
            println!("CLI: {:?}", cat.clis.iter().map(|c| format!("{}={}", c.id, c.installed)).collect::<Vec<_>>());
            println!("技能 {} 个，角色 {} 个", cat.skills.len(), cat.roles.len());
        }
    }
}
