//! HLS / m3u8 流媒体并发分片下载与合并器
//!
//! 流程：
//! 1. 拉取 m3u8 文本；如果是 Master Playlist（含 #EXT-X-STREAM-INF），自动选择最高码率子流。
//! 2. 解析所有分片 URL（及可选 #EXT-X-MAP 初始化分片）。
//! 3. 按线程数并发下载各分片到临时目录（已存在的分片直接跳过，实现暂停/续传）。
//! 4. 按顺序合并为 .ts（若本机 PATH 有 ffmpeg 则无损封装为 .mp4），清理临时分片。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Result};
use url::Url;

use crate::downloader::Prog;
use crate::models::Seg;

pub fn is_hls_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path_part = lower.split('?').next().unwrap_or(&lower);
    path_part.ends_with(".m3u8") || lower.contains(".m3u8?")
}

async fn fetch_text(
    client: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
) -> Result<(String, Url)> {
    let mut req = client.get(url);
    for (k, v) in headers {
        req = req.header(k.as_str(), v.as_str());
    }
    let resp = req.send().await.map_err(|e| anyhow!("请求 m3u8 失败：{}", e))?;
    if !resp.status().is_success() {
        return Err(anyhow!("请求 m3u8 返回 HTTP {}", resp.status().as_u16()));
    }
    let final_url = resp.url().clone();
    let text = resp.text().await.map_err(|e| anyhow!("读取 m3u8 失败：{}", e))?;
    Ok((text, final_url))
}

fn parse_attr(line: &str, key: &str) -> Option<String> {
    let pat = format!("{}=", key);
    let idx = line.find(&pat)?;
    let rest = &line[idx + pat.len()..];
    if let Some(quoted) = rest.strip_prefix('"') {
        let end = quoted.find('"')?;
        Some(quoted[..end].to_string())
    } else {
        let end = rest.find(',').unwrap_or(rest.len());
        Some(rest[..end].trim().to_string())
    }
}

fn pick_best_variant(playlist: &str, base: &Url) -> Option<String> {
    let lines: Vec<&str> = playlist.lines().map(|l| l.trim()).collect();
    let mut best: Option<(u64, String)> = None;
    for i in 0..lines.len() {
        if lines[i].starts_with("#EXT-X-STREAM-INF:") {
            let bw: u64 = parse_attr(lines[i], "BANDWIDTH")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            // 找下一条非空非注释行
            for line in lines.iter().skip(i + 1) {
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Ok(resolved) = base.join(line) {
                    if best.as_ref().map(|(b, _)| bw >= *b).unwrap_or(true) {
                        best = Some((bw, resolved.to_string()));
                    }
                }
                break;
            }
        }
    }
    best.map(|(_, u)| u)
}

struct MediaPlaylist {
    init_url: Option<String>,
    segments: Vec<String>,
    encrypted: bool,
}

fn parse_media_playlist(playlist: &str, base: &Url) -> MediaPlaylist {
    let mut init_url = None;
    let mut segments = Vec::new();
    let mut encrypted = false;

    for raw in playlist.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXT-X-KEY:") {
            if let Some(m) = parse_attr(line, "METHOD") {
                if !m.eq_ignore_ascii_case("NONE") {
                    encrypted = true;
                }
            }
            continue;
        }
        if line.starts_with("#EXT-X-MAP:") {
            if let Some(uri) = parse_attr(line, "URI") {
                if let Ok(u) = base.join(&uri) {
                    init_url = Some(u.to_string());
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if let Ok(u) = base.join(line) {
            segments.push(u.to_string());
        }
    }

    MediaPlaylist {
        init_url,
        segments,
        encrypted,
    }
}

pub async fn download_hls(
    client: reqwest::Client,
    url: &str,
    headers: Vec<(String, String)>,
    final_path: &Path,
    task_id: &str,
    concurrency: usize,
    prog: Arc<Prog>,
) -> Result<PathBuf> {
    let (mut text, mut base) = fetch_text(&client, url, &headers).await?;
    if !text.contains("#EXTM3U") {
        return Err(anyhow!("目标内容不是有效的 m3u8 播放列表"));
    }

    // Master Playlist 自动选最高画质
    if text.contains("#EXT-X-STREAM-INF:") {
        if let Some(variant) = pick_best_variant(&text, &base) {
            let (t2, b2) = fetch_text(&client, &variant, &headers).await?;
            text = t2;
            base = b2;
        }
    }

    let media = parse_media_playlist(&text, &base);
    if media.segments.is_empty() {
        return Err(anyhow!("m3u8 中未解析到任何媒体分片"));
    }
    if media.encrypted {
        return Err(anyhow!("检测到加密 HLS 流（EXT-X-KEY），暂不支持 DRM/加密解密"));
    }

    let mut urls = Vec::with_capacity(media.segments.len() + 1);
    if let Some(init) = media.init_url.clone() {
        urls.push(init);
    }
    urls.extend(media.segments);

    let total_segs = urls.len() as u64;
    // 用分片进度条展示 HLS 进度：每个 UI 槽位代表一段分片区间
    let ui_slots = concurrency.clamp(1, 16).min(urls.len());
    let per_slot = (total_segs + ui_slots as u64 - 1) / ui_slots as u64;
    let mut ui_segs = Vec::with_capacity(ui_slots);
    for i in 0..ui_slots {
        let start = i as u64 * per_slot;
        let end = ((i as u64 + 1) * per_slot).min(total_segs).saturating_sub(1);
        if start <= end {
            ui_segs.push(Seg {
                start,
                end,
                downloaded: 0,
            });
        }
    }
    if let Ok(mut s) = prog.segs.lock() {
        *s = ui_segs;
    }
    prog.ranges.store(true, Ordering::Relaxed);

    // 临时分片目录
    let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
    let tmp_dir = parent.join(format!(".mdm_hls_{}", &task_id[..8.min(task_id.len())]));
    std::fs::create_dir_all(&tmp_dir).map_err(|e| anyhow!("创建 HLS 临时目录失败：{}", e))?;

    // 检查已下载的分片（支持暂停续传）
    let mut already_bytes: u64 = 0;
    let mut already_done_segs: usize = 0;
    for idx in 0..urls.len() {
        let seg_file = tmp_dir.join(format!("{:06}.seg", idx));
        if let Ok(meta) = std::fs::metadata(&seg_file) {
            if meta.len() > 0 {
                already_bytes += meta.len();
                already_done_segs += 1;
                let slot = (idx as u64 / per_slot.max(1)) as usize;
                if let Ok(mut s) = prog.segs.lock() {
                    if let Some(x) = s.get_mut(slot) {
                        x.downloaded = x.downloaded.saturating_add(1);
                    }
                }
            }
        }
    }
    prog.downloaded.store(already_bytes, Ordering::Relaxed);
    prog.prev.store(already_bytes, Ordering::Relaxed);
    if already_done_segs > 0 {
        let est = (already_bytes as u128 * total_segs as u128 / already_done_segs as u128) as u64;
        prog.total.store(est.max(already_bytes), Ordering::Relaxed);
    }

    let next_idx = Arc::new(AtomicUsize::new(0));
    let done_segs_counter = Arc::new(AtomicUsize::new(already_done_segs));
    let urls = Arc::new(urls);
    let headers = Arc::new(headers);
    let tmp_dir_arc = Arc::new(tmp_dir.clone());
    let workers = concurrency.clamp(1, 16).min(urls.len());

    let mut handles = Vec::with_capacity(workers);
    for _ in 0..workers {
        let c = client.clone();
        let u_list = urls.clone();
        let hdrs = headers.clone();
        let dir = tmp_dir_arc.clone();
        let idx_counter = next_idx.clone();
        let done_counter = done_segs_counter.clone();
        let p = prog.clone();
        handles.push(tokio::spawn(async move {
            loop {
                if p.stopped() {
                    return Ok::<(), anyhow::Error>(());
                }
                let idx = idx_counter.fetch_add(1, Ordering::Relaxed);
                if idx >= u_list.len() {
                    return Ok(());
                }
                let seg_file = dir.join(format!("{:06}.seg", idx));
                if let Ok(meta) = std::fs::metadata(&seg_file) {
                    if meta.len() > 0 {
                        continue;
                    }
                }

                let seg_url = &u_list[idx];
                let mut ok = false;
                let mut last_err = String::new();
                for attempt in 1..=5u32 {
                    if p.stopped() {
                        return Ok(());
                    }
                    let mut req = c.get(seg_url);
                    for (k, v) in hdrs.iter() {
                        req = req.header(k.as_str(), v.as_str());
                    }
                    match req.send().await {
                        Ok(resp) if resp.status().is_success() => match resp.bytes().await {
                            Ok(bytes) => {
                                let part_file = dir.join(format!("{:06}.part", idx));
                                std::fs::write(&part_file, &bytes)?;
                                std::fs::rename(&part_file, &seg_file)?;
                                let cur_bytes = p.downloaded.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64;
                                let done_now = done_counter.fetch_add(1, Ordering::Relaxed) + 1;
                                let est = (cur_bytes as u128 * total_segs as u128 / done_now as u128) as u64;
                                p.total.store(est.max(cur_bytes), Ordering::Relaxed);
                                let slot = (idx as u64 / per_slot.max(1)) as usize;
                                if let Ok(mut s) = p.segs.lock() {
                                    if let Some(x) = s.get_mut(slot) {
                                        x.downloaded = (x.downloaded + 1).min(x.len());
                                    }
                                }
                                ok = true;
                                break;
                            }
                            Err(e) => last_err = e.to_string(),
                        },
                        Ok(resp) => last_err = format!("HTTP {}", resp.status().as_u16()),
                        Err(e) => last_err = e.to_string(),
                    }
                    tokio::time::sleep(Duration::from_millis(350 * attempt as u64)).await;
                }
                if !ok {
                    return Err(anyhow!("HLS 分片 {} 下载失败：{}", idx, last_err));
                }
            }
        }));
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

    if prog.stopped() {
        return Ok(final_path.to_path_buf());
    }
    if let Some(e) = first_err {
        return Err(e);
    }

    // 合并所有分片
    let is_fmp4 = media.init_url.is_some();
    let default_ext = if is_fmp4 { "mp4" } else { "ts" };
    let mut out_path = final_path.to_path_buf();
    if out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("m3u8"))
        .unwrap_or(true)
    {
        out_path.set_extension(default_ext);
    }

    let tmp_merged = out_path.with_extension(format!("{}.merging", default_ext));
    let mut out_file = std::fs::File::create(&tmp_merged)?;
    let mut total_written: u64 = 0;
    for idx in 0..urls.len() {
        let seg_file = tmp_dir.join(format!("{:06}.seg", idx));
        let bytes = std::fs::read(&seg_file)?;
        out_file.write_all(&bytes)?;
        total_written += bytes.len() as u64;
    }
    out_file.flush()?;
    drop(out_file);

    // 若本机装了 ffmpeg 且当前是 .ts，尝试无损转封装为 .mp4
    let mut actual_out = out_path.clone();
    if !is_fmp4 {
        let mp4_candidate = out_path.with_extension("mp4");
        #[cfg(windows)]
        let remux_ok = {
            use std::os::windows::process::CommandExt;
            std::process::Command::new("ffmpeg")
                .args(["-y", "-loglevel", "error", "-i"])
                .arg(&tmp_merged)
                .args(["-c", "copy", "-bsf:a", "aac_adtstoasc"])
                .arg(&mp4_candidate)
                .creation_flags(0x08000000)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        #[cfg(not(windows))]
        let remux_ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-i"])
            .arg(&tmp_merged)
            .args(["-c", "copy", "-bsf:a", "aac_adtstoasc"])
            .arg(&mp4_candidate)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if remux_ok && mp4_candidate.exists() {
            let _ = std::fs::remove_file(&tmp_merged);
            actual_out = mp4_candidate;
        } else {
            let _ = std::fs::rename(&tmp_merged, &out_path);
        }
    } else {
        let _ = std::fs::rename(&tmp_merged, &out_path);
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
    if let Ok(meta) = std::fs::metadata(&actual_out) {
        total_written = meta.len();
    }
    prog.total.store(total_written, Ordering::Relaxed);
    prog.downloaded.store(total_written, Ordering::Relaxed);

    Ok(actual_out)
}
