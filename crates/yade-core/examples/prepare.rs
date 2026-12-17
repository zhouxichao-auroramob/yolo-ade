//! 试一下在远程机器上准备仓库：cargo run --example prepare -- user@ip 仓库名 地址 分支
use yade_core::models::{prepare_repo, probe, Host};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let home = probe(&a[0], 22).expect("连不上");
    let h = Host { id: "t".into(), name: "t".into(), target: a[0].clone(), port: 22, home };
    println!("{:?}", prepare_repo(&h, &a[1], &a[2], &a[3]));
}
