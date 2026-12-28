//! 看一段回复会解析成什么：`cargo run --example blocks < 回复.md`
use std::io::Read;

fn main() {
    let mut t = String::new();
    std::io::stdin().read_to_string(&mut t).unwrap();
    println!("{}", serde_json::to_string(&yade_core::blocks::of(&t, 1)).unwrap());
}
