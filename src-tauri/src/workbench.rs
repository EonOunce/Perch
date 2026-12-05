//! 工作台主窗（DESIGN §16）：应用台账、计划册与设置都放在这里。
//!
//! 它是普通任务栏窗口，可以最大化、可以 Alt+Tab；桌面层的卡片仍只负责「一眼看见」。
//! 与快速记录窗不同，这里不透明、有系统边框——用户要在这里长时间编辑。

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};

pub const LABEL: &str = "workbench";
pub const WIDTH: f64 = 1280.0;
pub const HEIGHT: f64 = 776.0;
pub const MIN_WIDTH: f64 = 980.0;
pub const MIN_HEIGHT: f64 = 620.0;

pub fn open(app: &AppHandle) {
    on_main(app, |app| {
        if let Some(win) = app.get_webview_window(LABEL) {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
            return;
        }
        match build(app) {
            Ok(win) => {
                let _ = win.set_focus();
            }
            Err(err) => crate::probe_log::note(format!("[workbench] 建工作台失败：{err}")),
        }
    });
}

pub fn close(app: &AppHandle) {
    on_main(app, |app| {
        if let Some(win) = app.get_webview_window(LABEL) {
            let _ = win.hide();
        }
    });
}

fn on_main(app: &AppHandle, task: impl FnOnce(&AppHandle) + Send + 'static) {
    let handle = app.clone();
    if let Err(err) = app.run_on_main_thread(move || task(&handle)) {
        crate::probe_log::note(format!("[workbench] 主线程没接活：{err}"));
    }
}

fn build(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("workbench.html".into()))
        .title("栖迟 · 工作台")
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .resizable(true)
        .decorations(true)
        .transparent(false)
        .center()
        .build()
}

/// 与快速记录窗同样必须是 `async`：同步命令在主线程上执行，而 `open` 又把活儿排回主线程。
#[tauri::command]
pub async fn workbench_open(app: AppHandle) {
    open(&app);
}

#[tauri::command]
pub async fn workbench_close(app: AppHandle) {
    close(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_workbench_is_a_normal_resizable_window() {
        let src = include_str!("workbench.rs");
        assert!(src.contains(".decorations(true)"), "工作台要有系统边框");
        assert!(src.contains(".resizable(true)"), "要能最大化与拖动");
        assert!(
            !src.contains(concat!(".skip", "_taskbar")),
            "工作台是普通应用窗口，不该藏出任务栏"
        );
        assert!(
            !src.contains(concat!(".always", "_on_top")),
            "工作台不该置顶，卡片层的规则也不该混进来"
        );
    }

    #[test]
    fn the_window_commands_run_off_the_main_thread() {
        let src = include_str!("workbench.rs");
        for name in ["workbench_open", "workbench_close"] {
            assert!(
                src.contains(&format!("pub async fn {name}(")),
                "{name} 得是 async 命令，否则会在主线程上等自己排的任务"
            );
        }
    }

    #[test]
    fn the_window_loads_the_built_react_bundle() {
        let html = include_str!("../../src/workbench.html");
        assert!(
            html.contains("workbench-app/app.js"),
            "工作台要加载 Vite 产物"
        );
        assert!(
            html.contains("workbench-app/app.css"),
            "样式也要走同一份产物"
        );
        assert!(html.contains("study-meta.js"), "类别文案仍由卡片侧共用");
        let bundle =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/workbench-app/app.js");
        assert!(bundle.exists(), "构建产物要入库，cargo 才能独立打包");
    }

    #[test]
    fn the_default_size_leaves_room_for_a_week_grid() {
        let (width, height, min_width, min_height) =
            std::hint::black_box((WIDTH, HEIGHT, MIN_WIDTH, MIN_HEIGHT));
        assert!(width >= 1200.0 && height >= 720.0);
        assert!(min_width <= width && min_height <= height);
    }
}
