pub mod ftp;
pub mod hls;
pub mod probe;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

use crate::models::{Seg, Status, Task, TaskView};
use crate::settings::Settings;
use crate::store;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Default)]
pub struct Ctl {
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
}

/// 运行期进度载体：分片线程只碰这里，不碰任务表，减少锁竞争
pub struct Prog {
    pub total: AtomicU64,
    pub downloaded: AtomicU64,
    pub speed: AtomicU64,
    pub prev: AtomicU64,
    pub segs: StdMutex<Vec<Seg>>,
    pub ranges: AtomicBool,
    pub ctl: Ctl,
    pub error: StdMutex<Option<String>>,
    pub name: StdMutex<Option<String>>,
}

impl Prog {
    fn new(total: u64, downloaded: u64, segs: Vec<Seg>, ranges: bool) -> Self {
        Self {
            total: AtomicU64::new(total),
            downloaded: AtomicU64::new(downloaded),
            speed: AtomicU64::new(0),
            prev: AtomicU64::new(downloaded),
            segs: StdMutex::new(segs),
            ranges: AtomicBool::new(ranges),
            ctl: Ctl::default(),
            error: StdMutex::new(None),
            name: StdMutex::new(None),
        }
    }

    fn stopped(&self) -> bool {
        self.ctl.paused.load(Ordering::Relaxed) || self.ctl.cancelled.load(Ordering::Relaxed)
    }
}

struct Inner {
    tasks: Vec<Task>,
    progs: HashMap<String, Arc<Prog>>,
    settings: Settings,
    client: reqwest::Client,
    dirty: bool,
}

pub struct Manager {
    pub app: AppHandle,
    inner: Mutex<Inner>,
}

fn build_client(settings: &Settings) -> reqwest::Client {
    let mut b = reqwest::Client::builder()
        .user_agent(settings.user_agent.as_str())
        .connect_timeout(Duration::from_secs(settings.timeout_secs.clamp(5, 120)))
        .pool_max_idle_per_host(32);
    if !settings.proxy.is_empty() {
        if let Ok(p) = reqwest::Proxy::all(&settings.proxy) {
            b = b.proxy(p);
        }
    }
    b.build().unwrap_or_else(|_| reqwest::Client::new())
}

impl Manager {
    pub fn new(app: AppHandle) -> Arc<Self> {
        let settings = Settings::load().normalized();
        let client = build_client(&settings);

        let mut tasks = store::load_tasks();
        for t in tasks.iter_mut() {
            if matches!(t.status, Status::Downloading | Status::Probing) {
                t.status = Status::Queued;
            }
            if t.category.is_empty() {
                t.category = crate::settings::classify_filename(&t.name).to_string();
            }
            t.speed = 0;
        }

        Arc::new(Self {
            app,
            inner: Mutex::new(Inner {
                tasks,
                progs: HashMap::new(),
                settings,
                client,
                dirty: false,
            }),
        })
    }

    pub async fn http_client(&self) -> reqwest::Client {
        self.inner.lock().await.client.clone()
    }

    pub fn start_loops(self: &Arc<Self>) {
        let sched = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                Manager::scheduler(sched.clone()).await;
            }
        });

        let ticker = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut n: u32 = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;
                Manager::tick(ticker.clone()).await;
                n += 1;
                if n % 8 == 0 {
                    Manager::persist(&ticker).await;
                }
            }
        });
    }

    pub async fn settings(&self) -> Settings {
        self.inner.lock().await.settings.clone()
    }

    pub async fn apply_settings(&self, s: Settings) {
        let s = s.normalized();
        let _ = s.save();
        crate::settings::apply_auto_start(s.auto_start);
        let client = build_client(&s);
        let mut g = self.inner.lock().await;
        g.settings = s;
        g.client = client;
        g.dirty = true;
    }

    pub async fn snapshot(&self) -> Vec<TaskView> {
        let g = self.inner.lock().await;
        g.tasks.iter().map(|t| t.view()).collect()
    }

    pub async fn add(
        &self,
        url: String,
        save_dir: Option<String>,
        segments: Option<usize>,
        filename: Option<String>,
        source: &str,
        headers: Vec<(String, String)>,
    ) -> Result<TaskView, String> {
        let url = url.trim().to_string();
        if url.is_empty() {
            return Err("链接不能为空".into());
        }
        let lower = url.to_ascii_lowercase();
        let is_ftp = lower.starts_with("ftp://");
        if !is_ftp && !lower.starts_with("http://") && !lower.starts_with("https://") {
            return Err("仅支持 http / https / ftp 链接".into());
        }

        let is_hls = !is_ftp && (source == "hls" || hls::is_hls_url(&url));

        let (settings, existing) = {
            let g = self.inner.lock().await;
            let existing = g
                .tasks
                .iter()
                .find(|t| t.url == url && t.status != Status::Completed)
                .map(|t| t.view());
            (g.settings.clone(), existing)
        };
        if let Some(v) = existing {
            return Ok(v);
        }

        let raw_name = filename
            .filter(|f| !f.trim().is_empty())
            .map(|f| probe::sanitize(&f))
            .unwrap_or_else(|| {
                let mut n = probe::name_from_url(&url);
                if is_hls && n.to_ascii_lowercase().ends_with(".m3u8") {
                    n = format!("{}.mp4", &n[..n.len() - 5]);
                }
                n
            });
        let category = if is_hls {
            "Video".to_string()
        } else {
            crate::settings::classify_filename(&raw_name).to_string()
        };

        let is_default_dir = match save_dir.as_deref() {
            None => true,
            Some(d) => {
                let a = d.trim().trim_end_matches(&['\\', '/'][..]);
                let b = settings.save_dir.trim().trim_end_matches(&['\\', '/'][..]);
                a.is_empty() || a.eq_ignore_ascii_case(b)
            }
        };
        let mut dir = PathBuf::from(if is_default_dir {
            settings.save_dir.clone()
        } else {
            save_dir.clone().unwrap()
        });
        if settings.auto_categorize && is_default_dir {
            dir = dir.join(&category);
        }
        std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败: {}", e))?;

        let path = unique_path(&dir, &raw_name);
        let seg_count = segments.unwrap_or(settings.max_segments).clamp(1, 32);

        let task = Task {
            id: uuid::Uuid::new_v4().to_string(),
            url: url.clone(),
            name: path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| raw_name.clone()),
            save_path: path.to_string_lossy().to_string(),
            total: 0,
            downloaded: 0,
            supports_ranges: false,
            segments: Vec::new(),
            status: Status::Queued,
            error: None,
            created_at: now_ms(),
            finished_at: None,
            source: if is_hls { "hls".to_string() } else { source.to_string() },
            headers,
            is_ftp,
            is_hls,
            segment_count: seg_count,
            category,
            elapsed_ms: 0,
            speed: 0,
        };

        let view = task.view();
        {
            let mut g = self.inner.lock().await;
            g.tasks.insert(0, task);
            g.dirty = true;
        }
        self.persist().await;
        Ok(view)
    }

    pub async fn pause(&self, id: &str) -> Result<(), String> {
        let mut g = self.inner.lock().await;
        if let Some(p) = g.progs.get(id) {
            p.ctl.paused.store(true, Ordering::Relaxed);
        }
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            if matches!(t.status, Status::Downloading | Status::Probing | Status::Queued) {
                t.status = Status::Paused;
                t.speed = 0;
            }
        }
        g.dirty = true;
        Ok(())
    }

    pub async fn resume(&self, id: &str) -> Result<(), String> {
        let mut g = self.inner.lock().await;
        if g.progs.contains_key(id) {
            return Ok(());
        }
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            if matches!(t.status, Status::Paused | Status::Error | Status::Completed) && t.status != Status::Completed {
                t.status = Status::Queued;
                t.error = None;
            } else if t.status == Status::Completed {
                t.status = Status::Queued;
                t.downloaded = 0;
                t.elapsed_ms = 0;
                t.finished_at = None;
                t.segments.clear();
                let _ = std::fs::remove_file(&t.save_path);
            }
        }
        g.dirty = true;
        Ok(())
    }

    pub async fn pause_all(&self) -> usize {
        let mut g = self.inner.lock().await;
        let mut n = 0usize;
        for p in g.progs.values() {
            p.ctl.paused.store(true, Ordering::Relaxed);
        }
        for t in g.tasks.iter_mut() {
            if matches!(t.status, Status::Downloading | Status::Probing | Status::Queued) {
                t.status = Status::Paused;
                t.speed = 0;
                n += 1;
            }
        }
        g.dirty = true;
        n
    }

    pub async fn resume_all(&self) -> usize {
        let mut g = self.inner.lock().await;
        let mut n = 0usize;
        let active: Vec<String> = g.progs.keys().cloned().collect();
        for t in g.tasks.iter_mut() {
            if matches!(t.status, Status::Paused | Status::Error) && !active.contains(&t.id) {
                t.status = Status::Queued;
                t.error = None;
                n += 1;
            }
        }
        g.dirty = true;
        n
    }

    pub async fn clear_completed(&self) -> usize {
        let mut g = self.inner.lock().await;
        let before = g.tasks.len();
        g.tasks.retain(|t| t.status != Status::Completed);
        let removed = before.saturating_sub(g.tasks.len());
        if removed > 0 {
            g.dirty = true;
        }
        drop(g);
        if removed > 0 {
            self.persist().await;
        }
        removed
    }

    /// IDM 风格“刷新下载地址”：更换失效链接（及可选请求头）但保留已下载分片，直接断点续传
    pub async fn refresh_url(
        &self,
        id: &str,
        new_url: String,
        new_headers: Vec<(String, String)>,
    ) -> Result<TaskView, String> {
        let new_url = new_url.trim().to_string();
        if new_url.is_empty() {
            return Err("新链接不能为空".into());
        }
        let lower = new_url.to_ascii_lowercase();
        if !lower.starts_with("http://") && !lower.starts_with("https://") && !lower.starts_with("ftp://") {
            return Err("仅支持 http / https / ftp 链接".into());
        }
        let mut g = self.inner.lock().await;
        if let Some(p) = g.progs.get(id) {
            p.ctl.paused.store(true, Ordering::Relaxed);
        }
        let view = if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            t.url = new_url.clone();
            t.is_ftp = lower.starts_with("ftp://");
            t.is_hls = !t.is_ftp && hls::is_hls_url(&new_url);
            if !new_headers.is_empty() {
                for (k, v) in new_headers {
                    t.headers.retain(|(ek, _)| !ek.eq_ignore_ascii_case(&k));
                    t.headers.push((k, v));
                }
            }
            t.status = Status::Queued;
            t.error = None;
            t.speed = 0;
            t.view()
        } else {
            return Err("任务不存在".into());
        };
        g.dirty = true;
        drop(g);
        self.persist().await;
        Ok(view)
    }

    pub async fn remove(&self, id: &str, delete_file: bool) -> Result<(), String> {
        let mut g = self.inner.lock().await;
        if let Some(p) = g.progs.remove(id) {
            p.ctl.cancelled.store(true, Ordering::Relaxed);
        }
        let pos = g.tasks.iter().position(|t| t.id == id);
        if let Some(i) = pos {
            let t = g.tasks.remove(i);
            if delete_file && !t.save_path.is_empty() {
                let _ = std::fs::remove_file(&t.save_path);
            }
        }
        g.dirty = true;
        drop(g);
        self.persist().await;
        Ok(())
    }

    pub async fn persist(&self) {
        let tasks = {
            let mut g = self.inner.lock().await;
            if !g.dirty {
                return;
            }
            g.dirty = false;
            g.tasks.clone()
        };
        let _ = tokio::task::spawn_blocking(move || store::save_tasks(&tasks)).await;
    }

    // ---------------- 调度 ----------------

    async fn scheduler(self: Arc<Self>) {
        let ids = {
            let mut g = self.inner.lock().await;
            let limit = g.settings.max_concurrent.max(1);
            let running = g.progs.len();
            if running >= limit {
                Vec::new()
            } else {
                let slots = limit - running;
                let mut picked: Vec<String> = Vec::new();
                for t in g.tasks.iter_mut() {
                    if picked.len() >= slots {
                        break;
                    }
                    if t.status == Status::Queued {
                        t.status = Status::Probing;
                        picked.push(t.id.clone());
                    }
                }
                if !picked.is_empty() {
                    g.dirty = true;
                }
                picked
            }
        };

        for id in ids {
            let me = self.clone();
            tauri::async_runtime::spawn(async move {
                Manager::run(me.clone(), id).await;
            });
        }
    }

    /// 每 250ms 汇总一次速度与进度并推给前端
    async fn tick(self: Arc<Self>) {
        let views: Vec<TaskView> = {
            let mut g = self.inner.lock().await;
            let Inner { tasks, progs, .. } = &mut *g;
            for t in tasks.iter_mut() {
                match progs.get(&t.id) {
                    Some(p) => {
                        let cur = p.downloaded.load(Ordering::Relaxed);
                        let prev = p.prev.swap(cur, Ordering::Relaxed);
                        // tick 间隔 250ms，×4 换算成每秒
                        let inst = cur.saturating_sub(prev) as f64 * 4.0;
                        let old = p.speed.load(Ordering::Relaxed) as f64;
                        let smooth = if old <= 0.0 { inst } else { old * 0.6 + inst * 0.4 };
                        p.speed.store(smooth.max(0.0) as u64, Ordering::Relaxed);

                        t.speed = smooth as u64;
                        t.downloaded = cur;
                        if t.status == Status::Downloading {
                            t.elapsed_ms = t.elapsed_ms.saturating_add(250);
                        }
                        let pt = p.total.load(Ordering::Relaxed);
                        if pt > 0 {
                            t.total = pt;
                        }
                        if let Ok(segs) = p.segs.lock() {
                            t.segments = segs.clone();
                            t.segment_count = segs.len();
                        }
                        t.supports_ranges = p.ranges.load(Ordering::Relaxed);
                    }
                    None => {
                        t.speed = 0;
                    }
                }
            }
            tasks.iter().map(|t| t.view()).collect()
        };

        let _ = self.app.emit("tasks", &views);
    }

    // ---------------- 单任务执行 ----------------

    async fn run(self: Arc<Self>, id: String) {
        let (client, url, path, headers, is_ftp, is_hls, seg_count, total_hint, segs_hint, ranges_hint, limit_kb) = {
            let g = self.inner.lock().await;
            let t = match g.tasks.iter().find(|t| t.id == id) {
                Some(t) => t,
                None => return,
            };
            (
                g.client.clone(),
                t.url.clone(),
                PathBuf::from(&t.save_path),
                t.headers.clone(),
                t.is_ftp,
                t.is_hls,
                t.segment_count.max(1),
                t.total,
                t.segments.clone(),
                t.supports_ranges,
                g.settings.speed_limit_kb,
            )
        };

        if is_hls {
            let prog = Arc::new(Prog::new(0, 0, Vec::new(), true));
            {
                let mut g = self.inner.lock().await;
                g.progs.insert(id.clone(), prog.clone());
                if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
                    t.status = Status::Downloading;
                    t.error = None;
                }
                g.dirty = true;
            }
            let hls_res = hls::download_hls(
                client,
                &url,
                headers,
                &path,
                &id,
                seg_count,
                prog.clone(),
            )
            .await;
            let res = match hls_res {
                Ok(out_path) => {
                    let mut g = self.inner.lock().await;
                    if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
                        t.save_path = out_path.to_string_lossy().to_string();
                        if let Some(nm) = out_path.file_name() {
                            t.name = nm.to_string_lossy().to_string();
                        }
                    }
                    Ok(())
                }
                Err(e) => Err(e),
            };
            self.finish(id, res).await;
            return;
        }

        let mut total = total_hint;
        let mut ranges = ranges_hint;
        let mut probed_name: Option<String> = None;

        if !is_ftp && total == 0 {
            match probe::probe(&client, &url, &headers).await {
                Ok(p) => {
                    total = p.total;
                    ranges = p.ranges && total > 0;
                    probed_name = p.filename;
                }
                Err(e) => {
                    self.fail(&id, format!("解析链接失败：{}", e)).await;
                    return;
                }
            }
        }
        if is_ftp {
            ranges = false;
        }

        // 计算分片
        let mut segs = segs_hint;
        if !segs_valid(&segs, total) {
            segs = build_segments(total, seg_count);
        }

        // 探测到更准确的文件名时改名（开启自动分类时同步更新分类子目录）
        let mut final_path = path.clone();
        let mut new_cat: Option<String> = None;
        if let Some(nm) = probed_name {
            if !nm.is_empty() {
                let cur = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                if nm != cur {
                    let cat = crate::settings::classify_filename(&nm).to_string();
                    let (auto_cat, root_dir) = {
                        let g = self.inner.lock().await;
                        (g.settings.auto_categorize, PathBuf::from(&g.settings.save_dir))
                    };
                    if auto_cat && path.starts_with(&root_dir) {
                        let cat_dir = root_dir.join(&cat);
                        let _ = std::fs::create_dir_all(&cat_dir);
                        final_path = unique_path(&cat_dir, &nm);
                    } else {
                        final_path = dest_sibling(&path, &nm);
                    }
                    new_cat = Some(cat);
                }
            }
        }

        // 目标文件被删掉时，之前的续传记录作废
        if !final_path.exists() {
            segs.clear();
            segs = build_segments(total, seg_count);
        }

        // 已全部下完（比如上次在最后一块结束时被打断）
        if total > 0 && !segs.is_empty() && segs.iter().all(|s| s.is_done()) {
            self.complete(&id, &final_path, total).await;
            return;
        }

        let downloaded: u64 = segs.iter().map(|s| s.downloaded).sum();
        let prog = Arc::new(Prog::new(total, downloaded, segs.clone(), ranges));

        {
            let mut g = self.inner.lock().await;
            g.progs.insert(id.clone(), prog.clone());
            if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
                t.status = Status::Downloading;
                t.total = total;
                t.downloaded = downloaded;
                t.supports_ranges = ranges;
                t.segments = segs.clone();
                t.segment_count = segs.len();
                t.error = None;
                if final_path != path {
                    t.name = final_path
                        .file_name()
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_else(|| t.name.clone());
                    t.save_path = final_path.to_string_lossy().to_string();
                    if let Some(c) = new_cat {
                        t.category = c;
                    }
                }
            }
            g.dirty = true;
        }

        let result = if is_ftp {
            self.run_ftp(&url, &final_path, prog.clone()).await
        } else {
            let file = match open_target(&final_path, total, ranges) {
                Ok(f) => Arc::new(f),
                Err(e) => {
                    self.finish(id, Err(anyhow!("打开文件失败：{}", e))).await;
                    return;
                }
            };
            let per_seg_limit = if limit_kb > 0 {
                (limit_kb as u64 * 1024) / (segs.len().max(1) as u64)
            } else {
                0
            };
            let ctx = Arc::new(HttpCtx {
                client: client.clone(),
                url: url.clone(),
                headers: headers.clone(),
                file,
                prog: prog.clone(),
                limit_bps: per_seg_limit.max(1),
                limited: limit_kb > 0,
            });
            run_http(ctx, ranges).await
        };

        self.finish(id, result).await;
    }

    async fn run_ftp(&self, url: &str, path: &Path, prog: Arc<Prog>) -> Result<()> {
        let target = ftp::parse_url(url)?;
        let p = path.to_path_buf();
        let prog2 = prog.clone();
        let timeout = Duration::from_secs(60);
        let handle = tokio::task::spawn_blocking(move || {
            ftp::download(
                &target,
                &p,
                0,
                timeout,
                |size| {
                    if size > 0 {
                        prog2.total.store(size, Ordering::Relaxed);
                    }
                },
                |n| {
                    prog2.downloaded.fetch_add(n, Ordering::Relaxed);
                    !prog2.stopped()
                },
            )
        });
        let total = handle.await??;
        if total == 0 {
            let done = prog.downloaded.load(Ordering::Relaxed);
            prog.total.store(done, Ordering::Relaxed);
        }
        Ok(())
    }

    async fn have_paused(&self, id: &str) -> bool {
        let g = self.inner.lock().await;
        g.progs
            .get(id)
            .map(|p| p.ctl.paused.load(Ordering::Relaxed))
            .unwrap_or(false)
    }

    async fn finish(self: Arc<Self>, id: String, res: Result<()>) {
        let paused = self.have_paused(&id).await;
        let mut g = self.inner.lock().await;
        let prog = g.progs.remove(&id);

        let mut completed_now = false;
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            if let Some(p) = prog.as_ref() {
                if let Ok(segs) = p.segs.lock() {
                    t.segments = segs.clone();
                    t.segment_count = segs.len();
                }
                t.downloaded = p.downloaded.load(Ordering::Relaxed);
                let pt = p.total.load(Ordering::Relaxed);
                if pt > 0 {
                    t.total = pt;
                }
                t.supports_ranges = p.ranges.load(Ordering::Relaxed);
            }
            t.speed = 0;

            if paused {
                t.status = Status::Paused;
            } else {
                match res {
                    Ok(()) => {
                        let complete = if t.total > 0 {
                            t.downloaded >= t.total
                        } else {
                            true
                        };
                        if complete {
                            if t.total == 0 {
                                t.total = t.downloaded;
                            }
                            t.status = Status::Completed;
                            t.finished_at = Some(now_ms());
                            t.error = None;
                            completed_now = true;
                        } else {
                            t.status = Status::Error;
                            t.error = Some("连接提前结束，可重试续传".into());
                        }
                    }
                    Err(e) => {
                        t.status = Status::Error;
                        t.error = Some(e.to_string());
                    }
                }
            }
        }
        let (all_done, after_done, last_path) = {
            let any_pending = g.tasks.iter().any(|t| {
                matches!(t.status, Status::Queued | Status::Probing | Status::Downloading)
            });
            let lp = g
                .tasks
                .iter()
                .find(|t| t.id == id)
                .map(|t| t.save_path.clone())
                .unwrap_or_default();
            (!any_pending && completed_now, g.settings.after_done.clone(), lp)
        };
        g.dirty = true;
        drop(g);

        if completed_now {
            let _ = self.app.emit("completed", &id);
        }
        if all_done {
            match after_done.as_str() {
                "open_folder" => {
                    if !last_path.is_empty() {
                        crate::commands::reveal(&last_path, true);
                    }
                }
                "shutdown" => {
                    let _ = self.app.emit("after-done", "shutdown");
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        let _ = std::process::Command::new("shutdown")
                            .args(["/s", "/t", "60"])
                            .creation_flags(0x08000000)
                            .spawn();
                    }
                }
                _ => {}
            }
        }
        self.persist().await;
    }

    async fn fail(self: &Arc<Self>, id: &str, msg: String) {
        let mut g = self.inner.lock().await;
        g.progs.remove(id);
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            t.status = Status::Error;
            t.error = Some(msg);
            t.speed = 0;
        }
        g.dirty = true;
    }

    async fn complete(self: &Arc<Self>, id: &str, path: &Path, total: u64) {
        let mut g = self.inner.lock().await;
        if let Some(t) = g.tasks.iter_mut().find(|t| t.id == id) {
            t.status = Status::Completed;
            t.total = total;
            t.downloaded = total;
            t.finished_at = Some(now_ms());
            t.save_path = path.to_string_lossy().to_string();
            t.speed = 0;
        }
        g.dirty = true;
        drop(g);
        let _ = self.app.emit("completed", &id);
        self.persist().await;
    }
}

// ---------------- HTTP 分片执行 ----------------

struct HttpCtx {
    client: reqwest::Client,
    url: String,
    headers: Vec<(String, String)>,
    file: Arc<std::fs::File>,
    prog: Arc<Prog>,
    limit_bps: u64,
    limited: bool,
}

async fn run_http(ctx: Arc<HttpCtx>, ranges: bool) -> Result<()> {
    if !ranges {
        let single = ctx.clone();
        return single_stream(single).await;
    }

    let count = { ctx.prog.segs.lock().map(|s| s.len()).unwrap_or(1) };
    let mut handles = Vec::with_capacity(count);
    for i in 0..count {
        let c = ctx.clone();
        handles.push(tokio::spawn(async move { seg_worker(c, i).await }));
    }

    let mut first_err: Option<anyhow::Error> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e.into());
                }
            }
        }
    }
    match first_err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// 单个分片：循环 Range 请求，从已下载偏移续传，逐块落盘到文件对应位置
async fn seg_worker(ctx: Arc<HttpCtx>, idx: usize) -> Result<()> {
    let (mut offset, end) = {
        let segs = ctx.prog.segs.lock().map_err(|_| anyhow!("状态锁异常"))?;
        let s = segs.get(idx).ok_or_else(|| anyhow!("分片丢失"))?;
        (s.next_offset(), s.end)
    };

    let mut attempt: u32 = 0;

    while offset <= end {
        if ctx.prog.stopped() {
            return Ok(());
        }

        let mut req = ctx
            .client
            .get(&ctx.url)
            .header(reqwest::header::RANGE, format!("bytes={}-{}", offset, end));
        for (k, v) in &ctx.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > 5 {
                    return Err(anyhow!("分片 {} 连接失败：{}", idx, e));
                }
                tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
                continue;
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            return Ok(());
        }
        if !status.is_success() {
            attempt += 1;
            if attempt > 4 {
                return Err(anyhow!("分片 {} 请求失败：HTTP {}", idx, status.as_u16()));
            }
            tokio::time::sleep(Duration::from_millis(400 * attempt as u64)).await;
            continue;
        }

        // 服务端忽略了 Range，返回整个文件：此时无法继续分段，报错让上层回落
        if status == reqwest::StatusCode::OK && offset > 0 {
            return Err(anyhow!("服务器不支持断点续传（Range 被忽略）"));
        }

        let mut stream = resp.bytes_stream();
        while let Some(item) = stream.next().await {
            if ctx.prog.stopped() {
                return Ok(());
            }
            let chunk = match item {
                Ok(c) => c,
                Err(e) => {
                    attempt += 1;
                    if attempt > 5 {
                        return Err(anyhow!("分片 {} 读取失败：{}", idx, e));
                    }
                    tokio::time::sleep(Duration::from_millis(300 * attempt as u64)).await;
                    break;
                }
            };

            let remaining = end - offset + 1;
            let take = (chunk.len() as u64).min(remaining) as usize;
            if take > 0 {
                ftp::write_at(&ctx.file, &chunk[..take], offset)?;
                offset += take as u64;
                if let Ok(mut segs) = ctx.prog.segs.lock() {
                    if let Some(s) = segs.get_mut(idx) {
                        s.downloaded = offset - s.start;
                    }
                }
                ctx.prog.downloaded.fetch_add(take as u64, Ordering::Relaxed);

                if ctx.limited {
                    let secs = take as f64 / ctx.limit_bps as f64;
                    if secs > 0.002 {
                        tokio::time::sleep(Duration::from_secs_f64(secs)).await;
                    }
                }
            }
            if offset > end {
                break;
            }
        }

        if offset > end {
            return Ok(());
        }

        attempt += 1;
        if attempt > 6 {
            return Err(anyhow!("分片 {} 数据不完整（{}）", idx, offset));
        }
        tokio::time::sleep(Duration::from_millis(300 * attempt as u64)).await;
    }

    Ok(())
}

/// 不支持 Range 时的单流下载（无法续传，中途失败从头再来）
async fn single_stream(ctx: Arc<HttpCtx>) -> Result<()> {
    let mut attempt: u32 = 0;
    loop {
        if ctx.prog.stopped() {
            return Ok(());
        }
        let mut offset: u64 = if attempt == 0 {
            ctx.prog.downloaded.load(Ordering::Relaxed)
        } else {
            // 无 Range 支持，重试只能从头写
            if let Ok(mut s) = ctx.prog.segs.lock() {
                if let Some(x) = s.get_mut(0) {
                    x.downloaded = 0;
                }
            }
            0
        };

        let mut req = ctx.client.get(&ctx.url);
        if offset > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={}-", offset));
        }
        for (k, v) in &ctx.headers {
            req = req.header(k.as_str(), v.as_str());
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                attempt += 1;
                if attempt > 4 {
                    return Err(anyhow!("连接失败：{}", e));
                }
                tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
                continue;
            }
        };
        if !resp.status().is_success() {
            attempt += 1;
            if attempt > 3 {
                return Err(anyhow!("请求失败：HTTP {}", resp.status().as_u16()));
            }
            tokio::time::sleep(Duration::from_millis(500 * attempt as u64)).await;
            continue;
        }
        if resp.status() == reqwest::StatusCode::OK && offset > 0 {
            offset = 0;
        }

        let mut stream = resp.bytes_stream();
        let mut failed = false;
        while let Some(item) = stream.next().await {
            if ctx.prog.stopped() {
                return Ok(());
            }
            let chunk = match item {
                Ok(c) => c,
                Err(_) => {
                    failed = true;
                    break;
                }
            };
            ftp::write_at(&ctx.file, &chunk, offset)?;
            offset += chunk.len() as u64;
            if let Ok(mut segs) = ctx.prog.segs.lock() {
                if let Some(s) = segs.get_mut(0) {
                    s.downloaded = offset;
                }
            }
            ctx.prog.downloaded.store(offset, Ordering::Relaxed);
            ctx.prog.total.store(offset, Ordering::Relaxed);
            if ctx.limited {
                let secs = chunk.len() as f64 / ctx.limit_bps as f64;
                if secs > 0.002 {
                    tokio::time::sleep(Duration::from_secs_f64(secs)).await;
                }
            }
        }

        if !failed {
            return Ok(());
        }
        attempt += 1;
        if attempt > 3 {
            return Err(anyhow!("下载中断，该链接不支持断点续传"));
        }
        tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
    }
}

// ---------------- 工具 ----------------

fn segs_valid(segs: &[Seg], total: u64) -> bool {
    if segs.is_empty() || total == 0 {
        return false;
    }
    if segs[0].start != 0 {
        return false;
    }
    let mut expect = 0u64;
    for s in segs {
        if s.start != expect || s.downloaded > s.len() {
            return false;
        }
        expect = s.end + 1;
    }
    expect == total
}

fn build_segments(total: u64, want: usize) -> Vec<Seg> {
    if total == 0 {
        return vec![Seg {
            start: 0,
            end: u64::MAX - 1,
            downloaded: 0,
        }];
    }
    // 单块至少 1MB，避免小文件被切成几百块
    let max_by_size = (total / (1024 * 1024)).max(1) as usize;
    let n = want.clamp(1, 32).min(max_by_size).max(1);
    if n == 1 {
        return vec![Seg {
            start: 0,
            end: total - 1,
            downloaded: 0,
        }];
    }
    let chunk = total / n as u64;
    let mut out = Vec::with_capacity(n);
    let mut start = 0u64;
    for i in 0..n {
        let end = if i == n - 1 { total - 1 } else { start + chunk - 1 };
        out.push(Seg {
            start,
            end,
            downloaded: 0,
        });
        start = end + 1;
    }
    out
}

fn open_target(path: &Path, total: u64, ranges: bool) -> std::io::Result<std::fs::File> {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(path)?;
    if ranges && total > 0 {
        file.set_len(total)?;
    }
    Ok(file)
}

fn dest_sibling(path: &Path, name: &str) -> PathBuf {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let candidate = dir.join(probe::sanitize(name));
    if candidate.exists() && candidate != path {
        unique_path(dir, name)
    } else {
        candidate
    }
}

fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let name = probe::sanitize(name);
    let mut p = dir.join(&name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) if !a.is_empty() => (a.to_string(), format!(".{}", b)),
        _ => (name.clone(), String::new()),
    };
    for i in 1..10_000 {
        p = dir.join(format!("{} ({}){}", stem, i, ext));
        if !p.exists() {
            return p;
        }
    }
    p
}