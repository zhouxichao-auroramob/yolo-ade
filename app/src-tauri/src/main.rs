// 发布版不弹控制台窗口（Windows 才有影响）
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    yolo_ade_lib::run()
}
