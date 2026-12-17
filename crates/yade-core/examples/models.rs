//! 看一键导入能查到什么：
//! cargo run -p yade-core --example models              本机
//! cargo run -p yade-core --example models user@ip      远程
use yade_core::models;

fn main() {
    let t = std::time::Instant::now();
    let list = match std::env::args().nth(1) {
        Some(target) => {
            let home = models::probe(&target, 22).expect("连不上");
            eprintln!("家目录 {home}");
            let h = models::Host { id: "remote".into(), name: "远程".into(), target, port: 22, home };
            models::detect_remote(&h).expect("检测失败")
        }
        None => models::detect(),
    };
    for m in list {
        println!("{}", serde_json::to_string(&m).unwrap());
    }
    eprintln!("用时 {:?}", t.elapsed());
}
