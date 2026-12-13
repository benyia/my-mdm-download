use std::path::PathBuf;
use serde::{Deserialize, Serialize};

pub const DEFAULT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub save_dir: String,
    /// 同时下载的任务数
    pub max_concurrent: usize,
    /// 每个任务的默认分片数（线程数）
    pub max_segments: usize,
    /// 全局限速，单位 KB/s，0 表示不限速
    pub speed_limit_kb: u32,
    /// 浏览器接管本地桥接服务
    pub bridge_enabled: bool,
    pub bridge_port: u16,
    /// 单连接超时秒数
    pub timeout_secs: u64,
    /// 按文件类型自动分目录归档（类似 IDM 的 Video / Compressed / Programs 等）
    pub auto_categorize: bool,
    /// 代理地址，例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:7890，留空直连
    pub proxy: String,
    /// 默认 User-Agent
    pub user_agent: String,
    /// 点击关闭按钮时最小化到系统托盘
    pub minimize_to_tray: bool,
    /// 自动监听剪贴板里的下载链接
    pub clipboard_watch: bool,
    /// 全部下载完成后动作：none | open_folder | shutdown
    pub after_done: String,
    /// 开机自动启动（Windows HKCU\Software\Microsoft\Windows\CurrentVersion\Run）
    pub auto_start: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            save_dir: default_download_dir(),
            max_concurrent: 3,
            max_segments: 8,
            speed_limit_kb: 0,
            bridge_enabled: true,
            bridge_port: 17800,
            timeout_secs: 30,
            auto_categorize: true,
            proxy: String::new(),
            user_agent: DEFAULT_UA.to_string(),
            minimize_to_tray: true,
            clipboard_watch: false,
            after_done: "none".to_string(),
            auto_start: false,
        }
    }
}

pub fn default_download_dir() -> String {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(&profile).join("Downloads");
        if p.exists() {
            return p.to_string_lossy().to_string();
        }
        return profile;
    }
    std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| ".".into())
}

/// 根据文件名判断 IDM 风格分类（同时用作子目录名）
pub fn classify_filename(name: &str) -> &'static str {
    let ext = name
        .rsplit('.')
        .next()
        .filter(|e| *e != name)
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "flv" | "webm" | "ts" | "wmv" | "m4v" | "m3u8" => "Video",
        "mp3" | "flac" | "wav" | "aac" | "m4a" | "ogg" | "opus" | "wma" => "Music",
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" | "tgz" => "Compressed",
        "exe" | "msi" | "apk" | "dmg" | "deb" | "rpm" | "appimage" | "msix" => "Programs",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "md" | "csv" | "epub" => "Documents",
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" | "avif" => "Images",
        _ => "Other",
    }
}

impl Settings {
    pub fn load() -> Self {
        let path = crate::store::data_dir().join("settings.json");
        match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str::<Settings>(&s).unwrap_or_default(),
            Err(_) => {
                let s = Settings::default();
                let _ = s.save();
                s
            }
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = crate::store::data_dir();
        std::fs::create_dir_all(&dir)?;
        let text = serde_json::to_string_pretty(self).unwrap_or_default();
        std::fs::write(dir.join("settings.json"), text)
    }

    pub fn normalized(mut self) -> Self {
        self.max_concurrent = self.max_concurrent.clamp(1, 16);
        self.max_segments = self.max_segments.clamp(1, 32);
        self.bridge_port = if self.bridge_port < 1024 { 17800 } else { self.bridge_port };
        if self.save_dir.trim().is_empty() {
            self.save_dir = default_download_dir();
        }
        self.proxy = self.proxy.trim().to_string();
        if self.user_agent.trim().is_empty() {
            self.user_agent = DEFAULT_UA.to_string();
        }
        if !matches!(self.after_done.as_str(), "none" | "open_folder" | "shutdown") {
            self.after_done = "none".to_string();
        }
        self
    }
}

/// 写入或删除 Windows 当前用户的开机自启注册表项（无需管理员权限）
pub fn apply_auto_start(enabled: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        const VALUE_NAME: &str = "MDM";
        if enabled {
            if let Ok(exe) = std::env::current_exe() {
                let cmd_val = format!("\"{}\"", exe.to_string_lossy());
                let _ = std::process::Command::new("reg")
                    .args(["add", RUN_KEY, "/v", VALUE_NAME, "/t", "REG_SZ", "/d", &cmd_val, "/f"])
                    .creation_flags(0x08000000)
                    .status();
            }
        } else {
            let _ = std::process::Command::new("reg")
                .args(["delete", RUN_KEY, "/v", VALUE_NAME, "/f"])
                .creation_flags(0x08000000)
                .status();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = enabled;
    }
}
