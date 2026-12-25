//! 语音助手要看一眼时：把 ADE 自己的窗口拍成一张图。只拍自己的页面，不碰别的 App，也就不用「屏幕录制」权限。
use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::time::Duration;

/// 看过就删
pub struct Shot(pub PathBuf);
impl Drop for Shot {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// width：图缩到多宽（点）
#[cfg(target_os = "macos")]
pub fn take(win: &tauri::WebviewWindow, width: f64) -> Result<Shot, String> {
    use block2::RcBlock;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError, NSNumber};
    use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
    let (tx, rx) = channel::<Option<Vec<u8>>>();
    win.with_webview(move |w| {
        // with_webview 保证在主线程上，指针在这个闭包里有效
        let Some(mtm) = objc2::MainThreadMarker::new() else { return };
        let view: &WKWebView = unsafe { &*w.inner().cast() };
        let conf = unsafe { WKSnapshotConfiguration::new(mtm) };
        unsafe { conf.setSnapshotWidth(Some(&NSNumber::new_f64(width))) };
        let done = RcBlock::new(move |img: *mut NSImage, _: *mut NSError| {
            let jpg = unsafe { img.as_ref() }
                .and_then(|i| i.TIFFRepresentation())
                .and_then(|t| NSBitmapImageRep::imageRepWithData(&t))
                .and_then(|r| unsafe { r.representationUsingType_properties(NSBitmapImageFileType::JPEG, &NSDictionary::new()) })
                .map(|d| d.to_vec());
            let _ = tx.send(jpg);
        });
        unsafe { view.takeSnapshotWithConfiguration_completionHandler(Some(&conf), &done) };
    })
    .map_err(|e| e.to_string())?;
    let jpg = rx.recv_timeout(Duration::from_secs(5)).ok().flatten().ok_or("没拍到画面")?;
    let dir = yade_core::store::workspace_root().join("run/quick");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let at = dir.join(format!("see-{}.jpg", yade_core::now_ms()));
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&at).and_then(|mut f| f.write_all(&jpg)).map_err(|e| e.to_string())?;
    Ok(Shot(at))
}

#[cfg(not(target_os = "macos"))]
pub fn take(_: &tauri::WebviewWindow, _: f64) -> Result<Shot, String> {
    Err("这个系统上还不能看画面".into())
}
