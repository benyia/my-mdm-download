<div align="center">

# MDM

**Rust 内核 · 字节级分片 · IDM 风格体验 · Liquid Glass 皮肤的多线程下载器**

基于 Rust + Tauri 2 构建的轻量级 Windows 桌面下载器：1–32 线程断点续传、HLS/m3u8 流媒体并发合并、实时下载详情面板、浏览器 Cookie 透传与视频流悬浮嗅探、按类型自动分类归档——解压即用，开源免费，无弹窗广告。

[![Version](https://img.shields.io/badge/Version-0.2.0-7B68EE)](https://github.com/benyia/my-mdm-download/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-2021%20edition-DEA584?logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2.13-24C8DB?logo=tauri&logoColor=white)](https://tauri.app/)
[![Platform](https://img.shields.io/badge/Windows-10%2F11%20x64-0078D4?logo=windows&logoColor=white)](#快速开始)
[![License](https://img.shields.io/badge/License-MIT-yellow)](#license)

[核心功能](#核心功能) · [浏览器扩展](#浏览器接管与视频嗅探) · [架构](#项目架构) · [快速开始](#快速开始) · [从源码构建](#从源码构建)

</div>

![MDM 主界面](docs/img/hero.jpg)

---

## 核心功能

| 能力 | 说明 |
| --- | --- |
| **多线程分片加速** | `Range: bytes=0-0` 探测文件总长，切成 1–32 段并发拉取；Windows 下通过 `seek_write` 直接定位写入目标文件，无需临时分片与二次合并 |
| **分片级断点续传** | 每个分片独立持久化 `start / end / downloaded`，原子写入 `tasks.json`；暂停、崩溃、断网重启后原地续传 |
| **IDM 风格实时详情面板** | 新任务入队自动弹出（也可双击任务或点详情按钮打开），实时展示总进度、持续用时、**剩余时间（ETA）**、各线程分段进度条与线程状态表，支持直接调整限速与下载完成后动作 |
| **HLS / m3u8 流媒体下载** | 自动识别 `.m3u8` 播放列表，遇到 Master Playlist 自动选最高码率子流，并发下载分片并支持断点续传；合并为 `.ts`（若本机 PATH 有 `ffmpeg` 则自动无损封装为 `.mp4`），并实时估算总大小与剩余时间 |
| **失效链接刷新续传** | 类似 IDM“刷新下载地址”：临时鉴权链接过期后，可在暂停/失败任务上更换新 URL（及可选 Cookie/Referer）并**保留已下载进度直接续传** |
| **按文件类型自动归档** | 默认开启，自动按后缀归类到 `Video` / `Compressed` / `Programs` / `Music` / `Documents` / `Images` / `Other` 子目录（支持探测 `Content-Disposition` 真实文件名后二次归档） |
| **网络代理与自定义请求头** | 支持 HTTP / HTTPS / SOCKS5 代理、自定义默认 User-Agent；新建任务可单独填写文件名、Referer、Cookie、User-Agent |
| **系统托盘 / 开机自启 / 剪贴板** | 关闭窗口最小化到托盘保持后台下载；支持一键开关 Windows 开机自启（无需管理员权限）；可选开启剪贴板下载链接自动监听；支持全部完成后自动打开目录或 60 秒后关机 |
| **站点抓取 & FTP** | 内置静态页面资源嗅探与批量入队；内置轻量 FTP PASV 客户端 |
| **精准打开文件夹 / 打开文件** | 任务卡片文件夹按钮精准打开所在目录并选中目标文件，已完成任务另提供一键打开文件按钮 |

---

## 浏览器接管与视频嗅探

发布包内已附带压缩好的 **`mdm-extension-0.2.0.zip`**（仓库源码位于 `extension/`），支持 Chrome / Edge（MV3）：

1. 启动 MDM，确认设置页中「启用本地接管服务」已开启（默认端口 `17800`）。
2. 解压 `mdm-extension-0.2.0.zip`，在浏览器地址栏打开 `chrome://extensions`（或 `edge://extensions`），开启右上角**开发者模式**，点击**加载已解压的扩展程序**，选中解压后的扩展目录。
3. 安装完成后即可享受：
   - **自动接管下载**：浏览器触发下载时自动拦截并转交 MDM 多线程下载，自动透传当前站点的 **Cookie + Referer + User-Agent**（解决需登录态与防盗链站点下载）。
   - **网页视频/音频流实时嗅探**：自动检测页面播放中的 `.m3u8` / `.mp4` / `.flv` / `.webm` / `.mp3` / `.m4a` 等流媒体，在页面右上角显示 IDM 风格**悬浮下载条**，同时可在扩展弹窗中查看当前页全部嗅探结果并一键推送到 MDM。
   - **右键菜单**：链接或媒体元素右键即可“用 MDM 下载”。

命令行 / 脚本也可直接通过本地 HTTP Bridge 推送任务：

```powershell
# GET 推送
curl "http://127.0.0.1:17800/add?url=https%3A%2F%2Fexample.com%2Ffile.zip"

# POST JSON 推送（支持完整 Cookie / Referer / User-Agent）
curl -X POST http://127.0.0.1:17800/add -H "Content-Type: application/json" `
  -d '{"url":"https://example.com/video.m3u8","name":"demo.mp4","referer":"https://example.com/","cookie":"token=xxx"}'

# 健康检查
curl "http://127.0.0.1:17800/ping"
```

---

## 界面预览

| 设置页 | 新建下载 |
| --- | --- |
| ![设置](docs/img/settings.jpg) | ![新建下载](docs/img/modal.jpg) |

![空队列](docs/img/empty.jpg)

---

## 项目架构

```mermaid
flowchart LR
    EXT["Chrome / Edge MV3 扩展<br/>Cookie 透传 + 视频流嗅探"] -->|"POST /add"| BR["Bridge 127.0.0.1:17800"]
    UI["WebView2 前端<br/>250ms 实时事件流 + IDM 详情面板"] <-->|"invoke / emit"| CMD["commands.rs"]
    CMD --> SCH["Scheduler<br/>并发调度 + 自动归档 + 完成动作"]
    SCH --> HTTP["HTTP 分片引擎<br/>Range + seek_write"]
    SCH --> HLS["HLS / m3u8 引擎<br/>并发拉片 + 合并/转封装"]
    SCH --> FTP["FTP PASV 客户端"]
    SCH --> STORE["Store<br/>tasks.json 原子写"]
    BR --> SCH
```

目录结构：

```text
my-mdm-download/
├─ src-tauri/src/
│  ├─ main.rs            进程入口
│  ├─ lib.rs             Tauri 装配 / 系统托盘 / 剪贴板监听 / 窗口管理
│  ├─ commands.rs        前端 IPC 命令（任务管理、刷新链接、打开目录/文件、设置）
│  ├─ models.rs          Task / Seg / TaskView（含用时与分类字段）
│  ├─ store.rs           任务表原子持久化
│  ├─ settings.rs        配置持久化、自动分类规则、Windows 开机自启
│  ├─ scrape.rs          页面资源抓取
│  ├─ bridge.rs          本地 HTTP Bridge（GET/POST /add、/ping、/status）
│  └─ downloader/
│     ├─ mod.rs          多线程分片调度引擎、代理客户端、完成动作
│     ├─ hls.rs          HLS/m3u8 并发分片下载、续传、合并与 ffmpeg 转封装
│     ├─ probe.rs        链接探测（大小、Range 支持、Content-Disposition 文件名）
│     └─ ftp.rs          FTP PASV 客户端
├─ ui/                   零构建原生前端（index.html · styles.css · app.js）
├─ extension/            Chrome / Edge MV3 扩展（含悬浮视频嗅探条）
└─ docs/                 架构文档与截图
```

---

## 快速开始

1. 前往 [Releases](https://github.com/benyia/my-mdm-download/releases/latest) 下载 `mdm-0.2.0-windows-x64.zip`。
2. 解压到任意目录，双击 `mdm.exe` 即可运行（Windows 10/11 x64，需保持 `WebView2Loader.dll` 与 `mdm.exe` 在同一目录）。
3. 压缩包内已包含 `mdm-extension-0.2.0.zip`，解压后按上方[浏览器接管与视频嗅探](#浏览器接管与视频嗅探)步骤加载到 Chrome / Edge 即可使用。

> 如需 `.m3u8` 自动无损封装为 `.mp4`，在系统 `PATH` 中安装 `ffmpeg` 即可；未安装 `ffmpeg` 时会自动合并输出为可直接播放的 `.ts` 视频文件。

---

## 从源码构建

需要 Rust 1.77+ 与 Windows C/C++ 工具链（MSVC 或 MinGW/LLVM）。前端 `ui/` 为原生 HTML/CSS/JS，**无需 Node.js 或 npm 构建**。

```powershell
cd src-tauri
cargo build --release
# 产物位于 src-tauri/target/release/mdm.exe
```

仓库已配置 `.github/workflows/release.yml`：推送 `v*` 标签（如 `git tag v0.2.0 && git push origin v0.2.0`）会自动在 GitHub Actions 上编译 Windows x64 版本、打包主程序与扩展压缩包并发布到 Releases。

---

## License

MIT © 2026 MDM contributors

> MDM 是一个通用的 HTTP / HLS / FTP 下载工具，请仅用于你有权下载的内容，遵守目标站点服务条款与当地法律法规。
