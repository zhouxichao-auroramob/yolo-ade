fn main() {
    // 语音输入的小工具（Swift，用本机的语音识别）：编进 binaries/，打包时放进 App 里
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rerun-if-changed=asr/main.swift");
        let target = std::env::var("TARGET").unwrap_or_else(|_| "aarch64-apple-darwin".into());
        std::fs::create_dir_all("binaries").ok();
        let out = format!("binaries/yade-asr-{target}");
        let ok = std::process::Command::new("xcrun")
            .args(["swiftc", "-O", "asr/main.swift", "-o", &out])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            panic!("编译 asr/main.swift 失败（要装 Xcode 命令行工具：xcode-select --install）");
        }
    }
    tauri_build::build()
}
