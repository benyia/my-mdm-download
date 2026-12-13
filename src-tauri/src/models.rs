use serde::{Deserialize, Serialize};

/// 任务状态机：Queued -> Probing -> Downloading -> (Paused | Completed | Error)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Queued,
    Probing,
    Downloading,
    Paused,
    Completed,
    Error,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Seg {
    /// 起始字节（含）
    pub start: u64,
    /// 结束字节（含）
    pub end: u64,
    /// 已下载字节
    pub downloaded: u64,
}

impl Seg {
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start) + 1
    }

    pub fn remaining(&self) -> u64 {
        self.len().saturating_sub(self.downloaded)
    }

    pub fn next_offset(&self) -> u64 {
        self.start + self.downloaded
    }

    pub fn is_done(&self) -> bool {
        self.downloaded >= self.len()
    }
}

/// 落盘的持久化任务记录
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub url: String,
    pub name: String,
    pub save_path: String,
    pub total: u64,
    pub downloaded: u64,
    pub supports_ranges: bool,
    pub segments: Vec<Seg>,
    pub status: Status,
    pub error: Option<String>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    /// manual | browser | scrape | ftp | hls
    pub source: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub is_ftp: bool,
    #[serde(default)]
    pub is_hls: bool,
    #[serde(default)]
    pub segment_count: usize,
    #[serde(default)]
    pub category: String,
    /// 累计下载用时（毫秒）
    #[serde(default)]
    pub elapsed_ms: u64,
    /// 实时速度（字节/秒），只在内存里，不落盘
    #[serde(skip)]
    pub speed: u64,
}

impl Task {
    pub fn view(&self) -> TaskView {
        let done = if self.total > 0 {
            self.downloaded >= self.total
        } else {
            self.status == Status::Completed
        };
        let eta = if self.speed > 0 && self.total > self.downloaded && self.status == Status::Downloading {
            Some(self.total.saturating_sub(self.downloaded) / self.speed)
        } else {
            None
        };
        let cat = if self.category.is_empty() {
            crate::settings::classify_filename(&self.name).to_string()
        } else {
            self.category.clone()
        };
        TaskView {
            id: self.id.clone(),
            url: self.url.clone(),
            name: self.name.clone(),
            save_path: self.save_path.clone(),
            total: self.total,
            downloaded: self.downloaded,
            speed: if self.status == Status::Downloading { self.speed } else { 0 },
            eta,
            progress: if self.total > 0 {
                (self.downloaded as f64 / self.total as f64).min(1.0)
            } else if done {
                1.0
            } else {
                0.0
            },
            status: self.status,
            error: self.error.clone(),
            segments: self.segments.clone(),
            segment_count: self.segments.len(),
            supports_ranges: self.supports_ranges,
            created_at: self.created_at,
            finished_at: self.finished_at,
            source: self.source.clone(),
            is_hls: self.is_hls,
            category: cat,
            elapsed_ms: self.elapsed_ms,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskView {
    pub id: String,
    pub url: String,
    pub name: String,
    pub save_path: String,
    pub total: u64,
    pub downloaded: u64,
    pub speed: u64,
    pub eta: Option<u64>,
    pub progress: f64,
    pub status: Status,
    pub error: Option<String>,
    pub segments: Vec<Seg>,
    pub segment_count: usize,
    pub supports_ranges: bool,
    pub created_at: i64,
    pub finished_at: Option<i64>,
    pub source: String,
    pub is_hls: bool,
    pub category: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapedItem {
    pub url: String,
    pub name: String,
    pub ext: String,
    pub kind: String,
}
