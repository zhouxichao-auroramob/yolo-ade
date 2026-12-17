//! 不启动模型，验证远程开任务的命令：目录、问题、模型函数都对
use yade_core::models;

fn main() {
    let target = std::env::args().nth(1).expect("user@ip");
    let home = models::probe(&target, 22).unwrap();
    let h = models::Host { id: "r".into(), name: "远程".into(), target, port: 22, home: home.clone() };
    let dir = format!("{home}/.yolo/ade/.yade-check");
    let cmd = r#"pwd; print -r -- "[$YADE_PROMPT]"; whence -w codex agy; rmdir "$D""#;
    let script = models::remote_launch(&h, &dir, "id-1", r#"看一下 "登录" 接口 $HOME 'x'"#, cmd);
    let out = std::process::Command::new("zsh").args(["-l", "-c", &script]).output().unwrap();
    print!("{}", String::from_utf8_lossy(&out.stdout));
}
