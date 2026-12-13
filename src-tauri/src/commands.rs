use std::sync::Arc;

use serde::Serialize;
use tauri::State;

use crate::bridge;
use crate::downloader::Manager;
use crate::models::{ScrapedItem, TaskView};
use crate::settings::Settings;

#[tauri::command]
pub async fn list_tasks(mgr: State<'_, Arc<Manager>>) -> Result<Vec<TaskView>, String> {
    Ok(mgr.snapshot().await)
}

#[tauri::command]
pub async fn add_download(
    mgr: State<'_, Arc<Manager>>,
    url: String,
    save_dir: Option<String>,
    segments: Option<usize>,
    filename: Option<String>,
    referer: Option<String>,
    cookie: Option<String>,
    user_agent: Option<String>,
) -> Result<TaskView, String> {
    let mut headers = Vec::new();
    if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
        headers.push(("Referer".into(), r.trim().to_string()));
    }
    if let Some(c) = cookie.filter(|s| !s.trim().is_empty()) {
        headers.push(("Cookie".into(), c.trim().to_string()));
    }
    if let Some(ua) = user_agent.filter(|s| !s.trim().is_empty()) {
        headers.push(("User-Agent".into(), ua.trim().to_string()));
    }
    mgr.add(url, save_dir, segments, filename, "manual", headers)
        .await
}

#[tauri::command]
pub async fn add_batch(
    mgr: State<'_, Arc<Manager>>,
    urls: Vec<String>,
    save_dir: Option<String>,
    segments: Option<usize>,
    source: Option<String>,
) -> Result<usize, String> {
    let src = source.unwrap_or_else(|| "scrape".into());
    let mut ok = 0usize;
    for u in urls {
        if mgr
            .add(u, save_dir.clone(), segments, None, &src, Vec::new())
            .await
            .is_ok()
        {
            ok += 1;
        }
    }
    Ok(ok)
}

#[tauri::command]
pub async fn pause_task(mgr: State<'_, Arc<Manager>>, id: String) -> Result<(), String> {
    mgr.pause(&id).await
}

#[tauri::command]
pub async fn resume_task(mgr: State<'_, Arc<Manager>>, id: String) -> Result<(), String> {
    mgr.resume(&id).await
}

#[tauri::command]
pub async fn pause_all(mgr: State<'_, Arc<Manager>>) -> Result<usize, String> {
    Ok(mgr.pause_all().await)
}

#[tauri::command]
pub async fn resume_all(mgr: State<'_, Arc<Manager>>) -> Result<usize, String> {
    Ok(mgr.resume_all().await)
}

#[tauri::command]
pub async fn clear_completed(mgr: State<'_, Arc<Manager>>) -> Result<usize, String> {
    Ok(mgr.clear_completed().await)
}

#[tauri::command]
pub async fn refresh_task_url(
    mgr: State<'_, Arc<Manager>>,
    id: String,
    new_url: String,
    referer: Option<String>,
    cookie: Option<String>,
) -> Result<TaskView, String> {
    let mut headers = Vec::new();
    if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
        headers.push(("Referer".into(), r.trim().to_string()));
    }
    if let Some(c) = cookie.filter(|s| !s.trim().is_empty()) {
        headers.push(("Cookie".into(), c.trim().to_string()));
    }
    mgr.refresh_url(&id, new_url, headers).await
}

#[tauri::command]
pub async fn remove_task(mgr: State<'_, Arc<Manager>>, id: String, delete_file: bool) -> Result<(), String> {
    mgr.remove(&id, delete_file).await
}

/// 打开任务所在的文件夹并定位选中该文件
#[tauri::command]
pub async fn open_task(mgr: State<'_, Arc<Manager>>, id: String) -> Result<(), String> {
    let tasks = mgr.snapshot().await;
    let t = tasks.into_iter().find(|t| t.id == id).ok_or("任务不存在")?;
    reveal(&t.save_path, true);
    Ok(())
}

/// 直接使用系统默认程序打开已下载的文件
#[tauri::command]
pub async fn open_file(mgr: State<'_, Arc<Manager>>, id: String) -> Result<(), String> {
    let tasks = mgr.snapshot().await;
    let t = tasks.into_iter().find(|t| t.id == id).ok_or("任务不存在")?;
    if !std::path::Path::new(&t.save_path).exists() {
        return Err("文件不存在或已被移动".into());
    }
    reveal(&t.save_path, false);
    Ok(())
}

#[tauri::command]
pub fn reveal_path(path: String) -> Result<(), String> {
    reveal(&path, true);
    Ok(())
}

#[tauri::command]
pub async fn get_settings(mgr: State<'_, Arc<Manager>>) -> Result<Settings, String> {
    Ok(mgr.settings().await)
}

#[tauri::command]
pub async fn set_settings(mgr: State<'_, Arc<Manager>>, settings: Settings) -> Result<Settings, String> {
    mgr.apply_settings(settings).await;
    let s = mgr.settings().await;
    if s.bridge_enabled {
        let _ = bridge::start(s.bridge_port, mgr.inner().clone());
    } else {
        bridge::stop();
    }
    Ok(s)
}

#[tauri::command]
pub async fn scrape_page(mgr: State<'_, Arc<Manager>>, url: String, filter: String) -> Result<Vec<ScrapedItem>, String> {
    let client = mgr.http_client().await;
    crate::scrape::scrape(&client, &url, &filter)
        .await
        .map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BridgeStatus {
    pub running: bool,
    pub port: u16,
    pub url: String,
}

#[tauri::command]
pub fn bridge_status() -> BridgeStatus {
    match bridge::running_port() {
        Some(p) => BridgeStatus {
            running: true,
            port: p,
            url: format!("http://127.0.0.1:{}/ping", p),
        },
        None => BridgeStatus {
            running: false,
            port: 0,
            url: String::new(),
        },
    }
}

#[tauri::command]
pub async fn restart_bridge(mgr: State<'_, Arc<Manager>>, port: u16) -> Result<BridgeStatus, String> {
    let p = bridge::start(port, mgr.inner().clone())?;
    Ok(BridgeStatus {
        running: true,
        port: p,
        url: format!("http://127.0.0.1:{}/ping", p),
    })
}

#[tauri::command]
pub fn default_dir() -> String {
    crate::settings::default_download_dir()
}

pub fn reveal(path: &str, select: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::path::Path;
        let normalized = path.replace('/', "\\");
        let p = Path::new(&normalized);
        let raw = if select {
            if p.exists() {
                format!("/select,\"{}\"", normalized)
            } else if let Some(parent) = p.parent().filter(|d| d.exists()) {
                format!("\"{}\"", parent.to_string_lossy())
            } else {
                format!("\"{}\"", normalized)
            }
        } else {
            format!("\"{}\"", normalized)
        };
        let _ = std::process::Command::new("explorer.exe")
            .raw_arg(raw)
            .creation_flags(0x08000000)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        let _ = select;
    }
}

#[tauri::command]
pub async fn pick_directory(current: Option<String>) -> Result<Option<String>, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let cur = current.unwrap_or_default().replace('\'', "");
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms | Out-Null; \
             $d = New-Object System.Windows.Forms.FolderBrowserDialog; \
             $d.Description = '选择下载保存目录'; \
             $d.ShowNewFolderButton = $true; \
             if ('{}' -ne '' -and (Test-Path '{}')) {{ $d.SelectedPath = '{}' }}; \
             if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ Write-Output $d.SelectedPath }}",
            cur, cur, cur
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-STA", "-WindowStyle", "Hidden", "-Command", &script])
            .creation_flags(0x08000000)
            .output()
            .map_err(|e| e.to_string())?;
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if s.is_empty() {
            Ok(None)
        } else {
            Ok(Some(s))
        }
    }
    #[cfg(not(windows))]
    {
        let _ = current;
        Ok(None)
    }
}
