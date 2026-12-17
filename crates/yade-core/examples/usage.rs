//! 看各账号用量；agy 会在后台开一下再关：cargo run --example usage
fn main() {
    let clis: Vec<String> = ["claude", "codex", "agy", "kimi"].iter().map(|s| s.to_string()).collect();
    let first = yade_core::usage::all(&clis);
    println!("第一次 agy：{:?}", first.iter().find(|u| u.cli == "agy").and_then(|u| u.note.clone()));
    std::thread::sleep(std::time::Duration::from_secs(12));
    for u in yade_core::usage::all(&clis) {
        let w: Vec<String> = u.windows.iter().map(|w| format!("{} {:.1}%", w.label, w.used)).collect();
        println!("{}：{}", u.cli, if w.is_empty() { u.note.unwrap_or_default() } else { w.join("，") });
    }
}
