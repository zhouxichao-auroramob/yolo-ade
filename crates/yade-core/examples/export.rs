//! 把本机发现结果导出成 JSON，给界面在浏览器里做测试用：
//! cargo run -p yade-core --example export > fixture.json
use yade_core::{catalog, sessions::Scanner, store::Store};

fn main() {
    let store = Store::in_memory().unwrap();
    let scanner = Scanner::default();
    // 测试数据：把本机最近的 Claude 会话当成 ADE 里建的任务
    let candidates: Vec<serde_json::Value> = vec![];
    let ov = scanner.overview(&store);
    let details: serde_json::Map<String, serde_json::Value> = ov
        .conversations
        .iter()
        .filter_map(|c| Some((c.id.clone(), serde_json::to_value(scanner.detail(&store, &c.id)?).ok()?)))
        .collect();
    let out = serde_json::json!({ "candidates": candidates, "overview": ov, "details": details, "catalog": catalog::catalog() });
    println!("{}", serde_json::to_string(&out).unwrap());
}
