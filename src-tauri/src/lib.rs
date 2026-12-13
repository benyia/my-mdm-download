mod bridge;
mod commands;
mod downloader;
mod models;
mod scrape;
mod settings;
mod store;

use std::sync::Arc;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager as _, WindowEvent};

pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle().clone();
            let mgr = downloader::Manager::new(handle.clone());
            app.manage(mgr.clone());
            mgr.start_loops();

            let m = mgr.clone();
            tauri::async_runtime::spawn(async move {
                let s = m.settings().await;
                if s.bridge_enabled {
                    let _ = bridge::start(s.bridge_port, m.clone());
                }
            });

            // 系统托盘
            setup_tray(app, mgr.clone());

            // 剪贴板链接监听（仅在设置开启时生效）
            start_clipboard_watcher(handle.clone(), mgr.clone());

            // 透明无边框窗口在某些环境下创建时未置 WS_VISIBLE，显式显示一次
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.set_focus();

                // 关闭窗口时根据 minimize_to_tray 决定隐藏到托盘还是退出
                let win_for_close = win.clone();
                let mgr_for_close = mgr.clone();
                win.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        let hide = tauri::async_runtime::block_on(async {
                            mgr_for_close.settings().await.minimize_to_tray
                        });
                        if hide {
                            api.prevent_close();
                            let _ = win_for_close.hide();
                        }
                    }
                });

                // WebView2 + 透明窗口首次合成会丢 backdrop-filter 图层（玻璃卡片整片消失），
                // 启动后抖动 1px 尺寸可强制重建合成层。
                let w = win.clone();
                std::thread::spawn(move || {
                    for delay in [700u64, 1600] {
                        std::thread::sleep(std::time::Duration::from_millis(delay));
                        if let Ok(sz) = w.inner_size() {
                            let _ = w.set_size(tauri::PhysicalSize::new(sz.width + 1, sz.height + 1));
                            std::thread::sleep(std::time::Duration::from_millis(90));
                            let _ = w.set_size(tauri::PhysicalSize::new(sz.width, sz.height));
                        }
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_tasks,
            commands::add_download,
            commands::add_batch,
            commands::pause_task,
            commands::resume_task,
            commands::pause_all,
            commands::resume_all,
            commands::clear_completed,
            commands::refresh_task_url,
            commands::remove_task,
            commands::open_task,
            commands::open_file,
            commands::reveal_path,
            commands::get_settings,
            commands::set_settings,
            commands::scrape_page,
            commands::bridge_status,
            commands::restart_bridge,
            commands::default_dir,
            commands::pick_directory,
        ])
        .run(tauri::generate_context!())
        .expect("MDM 启动失败");
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn setup_tray(app: &tauri::App, mgr: Arc<downloader::Manager>) {
    let Ok(item_show) = MenuItem::with_id(app, "show", "显示主窗口", true, None::<&str>) else {
        return;
    };
    let Ok(item_new) = MenuItem::with_id(app, "new", "新建下载", true, None::<&str>) else {
        return;
    };
    let Ok(item_pause_all) = MenuItem::with_id(app, "pause_all", "全部暂停", true, None::<&str>) else {
        return;
    };
    let Ok(item_resume_all) = MenuItem::with_id(app, "resume_all", "全部继续", true, None::<&str>) else {
        return;
    };
    let Ok(item_quit) = MenuItem::with_id(app, "quit", "退出 MDM", true, None::<&str>) else {
        return;
    };
    let Ok(menu) = Menu::with_items(
        app,
        &[&item_show, &item_new, &item_pause_all, &item_resume_all, &item_quit],
    ) else {
        return;
    };

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("MDM 多线程下载器")
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "new" => {
                show_main(app);
                let _ = app.emit("open-add", "");
            }
            "pause_all" => {
                let m = mgr.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = m.pause_all().await;
                });
            }
            "resume_all" => {
                let m = mgr.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = m.resume_all().await;
                });
            }
            "quit" => {
                bridge::stop();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    let _ = builder.build(app);
}

fn looks_like_download_url(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.len() > 2048 {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")) {
        return None;
    }
    let path_part = lower.split('?').next().unwrap_or(&lower);
    let exts = [
        ".zip", ".rar", ".7z", ".tar", ".gz", ".xz", ".bz2", ".iso",
        ".exe", ".msi", ".apk", ".dmg", ".deb", ".rpm",
        ".mp4", ".mkv", ".avi", ".mov", ".flv", ".webm", ".ts", ".m3u8",
        ".mp3", ".flac", ".wav", ".aac", ".m4a",
        ".pdf", ".epub", ".docx", ".xlsx", ".pptx",
    ];
    if exts.iter().any(|e| path_part.ends_with(e)) || lower.contains(".m3u8?") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn start_clipboard_watcher(app: tauri::AppHandle, mgr: Arc<downloader::Manager>) {
    tauri::async_runtime::spawn(async move {
        let mut last = read_clipboard_text().unwrap_or_default();
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(900)).await;
            let enabled = mgr.settings().await.clipboard_watch;
            if !enabled {
                if let Some(cur) = read_clipboard_text() {
                    last = cur;
                }
                continue;
            }
            if let Some(cur) = read_clipboard_text() {
                if cur != last {
                    last = cur.clone();
                    if let Some(url) = looks_like_download_url(&cur) {
                        show_main(&app);
                        let _ = app.emit("clipboard-url", url);
                    }
                }
            }
        }
    });
}

#[cfg(windows)]
fn read_clipboard_text() -> Option<String> {
    use std::ffi::c_void;
    const CF_UNICODETEXT: u32 = 13;

    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(hmem: *mut c_void) -> *const u16;
        fn GlobalUnlock(hmem: *mut c_void) -> i32;
    }

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let result = if !handle.is_null() {
            let ptr = GlobalLock(handle);
            if !ptr.is_null() {
                let mut len = 0usize;
                while len < 4096 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let slice = std::slice::from_raw_parts(ptr, len);
                let s = String::from_utf16_lossy(slice);
                GlobalUnlock(handle);
                Some(s)
            } else {
                None
            }
        } else {
            None
        };
        CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_text() -> Option<String> {
    None
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<Arc<downloader::Manager>>();
}
