//! 悬浮计时小窗（DESIGN §16.7）：工作台关掉后仍能看见番茄钟还剩多久。
//!
//! 它是用户自己叫出来的工具窗，不是卡片：不藏进 Alt+Tab，但只在这个窗口开着时置顶，
//! 收起就彻底消失。卡片「不置顶」那条约束不在这里复用，也不要被它带歪。

use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindow};

pub const LABEL: &str = "float";
pub const WIDTH: f64 = 236.0;
pub const HEIGHT: f64 = 112.0;
const MARGIN: f64 = 24.0;

pub fn open(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = handle.get_webview_window(LABEL) {
            let _ = win.show();
            return;
        }
        match build(&handle) {
            Ok(win) => {
                let _ = win.show();
            }
            Err(err) => crate::probe_log::note(format!("[float] 建悬浮窗失败：{err}")),
        }
    });
}

pub fn close(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(win) = handle.get_webview_window(LABEL) {
            let _ = win.hide();
        }
    });
}

pub fn toggle(app: &AppHandle) {
    let visible = app
        .get_webview_window(LABEL)
        .and_then(|win| win.is_visible().ok())
        .unwrap_or(false);
    if visible {
        close(app);
    } else {
        open(app);
    }
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let win = tauri::WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("float.html".into()))
        .title("悬浮计时")
        .inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .shadow(true)
        .visible(false)
        .build()?;
    place(&win);
    Ok(win)
}

/// 默认放在主屏右上角，避开桌面右下角的卡片。
fn place(win: &WebviewWindow) {
    let monitor = win.primary_monitor().ok().flatten();
    let Some(monitor) = monitor else {
        return;
    };
    let scale = monitor.scale_factor();
    let size = monitor.size().to_logical::<f64>(scale);
    let pos = LogicalPosition::new(size.width - WIDTH - MARGIN, 96.0);
    let _ = win.set_position(pos);
    let _ = win.set_size(LogicalSize::new(WIDTH, HEIGHT));
}

#[tauri::command]
pub async fn float_open(app: AppHandle) {
    open(&app);
}

#[tauri::command]
pub async fn float_close(app: AppHandle) {
    close(&app);
}

#[tauri::command]
pub async fn float_toggle(app: AppHandle) {
    toggle(&app);
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_floating_timer_is_a_small_frameless_tool_window() {
        let src = include_str!("float.rs");
        assert!(src.contains(".decorations(false)"), "悬浮窗不要标题栏");
        assert!(src.contains(".skip_taskbar(true)"), "不占任务栏");
        assert!(
            src.contains(".always_on_top(true)"),
            "开着时要在其他窗口之上"
        );
        assert!(src.contains(".visible(false)"), "先摆位置再露面，别闪一下");
    }

    #[test]
    fn the_floating_timer_loads_its_own_plain_page() {
        let html = include_str!("../../src/float.html");
        assert!(html.contains("float.js"), "悬浮窗走纯 HTML/JS");
        assert!(!html.contains("workbench-app"), "不复用工作台的 React 产物");
    }
}
