//! 看本机各模型能选的型号：cargo run --example variants
fn main() {
    for m in yade_core::models::discover().into_iter().filter(|m| m.kind != "none") {
        let v: Vec<String> = m.variants.iter().take(8).map(|v| format!("{}{}", v.id, if v.efforts.is_empty() { String::new() } else { format!("[{}]", v.efforts.join("/")) })).collect();
        println!("{} | 默认 {:?} {:?} | {} 个：{}", m.name, m.default_variant, m.default_effort, m.variants.len(), v.join("  "));
    }
}
