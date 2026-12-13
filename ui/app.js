/* MDM 前端逻辑（原生 JS，无构建步骤） */

const TAURI = window.__TAURI__;
const invoke = TAURI
  ? TAURI.core.invoke
  : async (cmd, args) => mockInvoke(cmd, args);
const listen = TAURI ? TAURI.event.listen : async () => () => {};
const getWin = TAURI ? () => TAURI.window.getCurrentWindow() : null;

/* ---------------- 状态 ---------------- */

const state = {
  tasks: [],
  filter: 'all',
  query: '',
  settings: null,
  scrape: [],
  history: new Array(24).fill(0),
  nodes: new Map(),
  seenIds: new Set(),
  booted: false,
};

/* ---------------- 工具 ---------------- */

const $ = (s) => document.querySelector(s);
const $$ = (s) => Array.from(document.querySelectorAll(s));

function fmtBytes(n) {
  if (!n || n < 0) return '0 B';
  const u = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return (i === 0 ? Math.round(v) : v.toFixed(v >= 100 ? 0 : 1)) + ' ' + u[i];
}

function fmtSpeed(n) {
  if (!n) return '0 B/s';
  return fmtBytes(n) + '/s';
}

function fmtEta(sec) {
  if (!sec || sec <= 0 || !isFinite(sec)) return '--';
  if (sec < 60) return Math.round(sec) + ' 秒';
  if (sec < 3600) return Math.floor(sec / 60) + ' 分 ' + Math.round(sec % 60) + ' 秒';
  return Math.floor(sec / 3600) + ' 时 ' + Math.floor((sec % 3600) / 60) + ' 分';
}

function fmtDuration(ms) {
  if (!ms || ms <= 0 || !isFinite(ms)) return '';
  if (ms < 1000) return (ms / 1000).toFixed(1) + ' 秒';
  const sec = Math.round(ms / 1000);
  if (sec < 60) return sec + ' 秒';
  if (sec < 3600) return Math.floor(sec / 60) + ' 分 ' + (sec % 60) + ' 秒';
  return Math.floor(sec / 3600) + ' 时 ' + Math.floor((sec % 3600) / 60) + ' 分';
}

function extOf(name) {
  const i = name.lastIndexOf('.');
  return i > 0 ? name.slice(i + 1).toUpperCase().slice(0, 4) : 'FILE';
}

function kindOf(name) {
  const e = extOf(name).toLowerCase();
  if (['mp4', 'mkv', 'avi', 'mov', 'flv', 'webm', 'ts', 'wmv'].includes(e)) return 'video';
  if (['mp3', 'flac', 'wav', 'aac', 'm4a', 'ogg'].includes(e)) return 'audio';
  if (['zip', 'rar', '7z', 'tar', 'gz', 'iso'].includes(e)) return 'archive';
  if (['jpg', 'jpeg', 'png', 'gif', 'webp', 'svg', 'bmp'].includes(e)) return 'image';
  if (['exe', 'msi', 'apk', 'dmg', 'deb'].includes(e)) return 'app';
  if (['txt', 'pdf', 'json', 'csv', 'srt', 'md'].includes(e)) return 'text';
  return 'other';
}

function toast(msg, kind = '') {
  const el = document.createElement('div');
  el.className = 'toast ' + kind;
  el.textContent = msg;
  $('#toast-wrap').appendChild(el);
  setTimeout(() => {
    el.style.transition = 'opacity .3s, transform .3s';
    el.style.opacity = '0';
    el.style.transform = 'translateY(6px)';
    setTimeout(() => el.remove(), 320);
  }, 2200);
}

/* ---------------- 渲染：任务 ---------------- */

const ICONS = {
  pause: '<svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><rect x="7" y="5" width="3.5" height="14" rx="1.2"/><rect x="13.5" y="5" width="3.5" height="14" rx="1.2"/></svg>',
  play: '<svg viewBox="0 0 24 24" width="13" height="13" fill="currentColor"><path d="M8 5.5v13l11-6.5z"/></svg>',
  folder: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7a2 2 0 0 1 2-2h4l2 2.5h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/></svg>',
  openFile: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M14 3h7v7"/><path d="M10 14 21 3"/><path d="M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5"/></svg>',
  link: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/></svg>',
  detail: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="M7 9h10M7 13h6M7 17h4"/></svg>',
  trash: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16"/><path d="M9 7V5h6v2"/><path d="M6 7l1 13h10l1-13"/></svg>',
  retry: '<svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="M20 12a8 8 0 1 1-2.6-5.9"/><path d="M20 4v5h-5"/></svg>',
};

function createNode(t) {
  const el = document.createElement('div');
  el.className = 'task';
  el.dataset.id = t.id;
  el.innerHTML = `
    <div class="task-icon ${kindOf(t.name)}"><span class="ext"></span></div>
    <div class="task-main">
      <div class="task-name-row">
        <span class="task-name"></span>
        <span class="task-badge"></span>
      </div>
      <div class="task-meta"></div>
      <div class="track"><div class="fill"></div></div>
      <div class="segs"></div>
    </div>
    <div class="task-right">
      <div class="task-pct"></div>
      <div class="task-actions">
        <button class="icon-btn" data-act="toggle" title="暂停/继续"></button>
        <button class="icon-btn" data-act="detail" title="下载详情面板（线程进度/剩余时间）">${ICONS.detail}</button>
        <button class="icon-btn hidden" data-act="refreshUrl" title="刷新下载地址（失效续传）">${ICONS.link}</button>
        <button class="icon-btn hidden" data-act="openFile" title="打开文件">${ICONS.openFile}</button>
        <button class="icon-btn" data-act="open" title="打开所在文件夹">${ICONS.folder}</button>
        <button class="icon-btn danger" data-act="remove" title="移除任务">${ICONS.trash}</button>
      </div>
    </div>`;
  return el;
}

function updateNode(el, t) {
  const status = t.status;
  el.className = 'task';
  if (status === 'downloading' || status === 'probing') el.classList.add('is-running');
  if (status === 'completed') el.classList.add('is-done');
  if (status === 'paused' || status === 'queued') el.classList.add('is-paused');
  if (status === 'error') el.classList.add('is-error');

  const icon = el.querySelector('.task-icon');
  icon.className = 'task-icon ' + kindOf(t.name);
  const ext = el.querySelector('.ext');
  const label = status === 'completed' ? 'DONE' : status === 'error' ? 'ERR' : extOf(t.name);
  if (ext.textContent !== label) ext.textContent = label;

  el.querySelector('.task-name').textContent = t.name;
  el.querySelector('.task-name').title = t.savePath || t.url;

  const badge = el.querySelector('.task-badge');
  const srcLabel = { browser: '浏览器', scrape: '抓取', ftp: 'FTP', hls: 'HLS流', manual: '' }[t.source] || '';
  const threads = t.isHls ? 'HLS并发' : (t.supportsRanges && t.segmentCount > 1 ? t.segmentCount + ' 线程' : '单线程');
  const text = [threads, srcLabel].filter(Boolean).join(' · ');
  if (badge.textContent !== text) badge.textContent = text;

  const meta = el.querySelector('.task-meta');
  let metaText;
  if (status === 'error') {
    metaText = '失败：' + (t.error || '未知错误');
  } else if (status === 'completed') {
    const durMs = t.elapsedMs > 0
      ? t.elapsedMs
      : (t.finishedAt && t.createdAt && t.finishedAt > t.createdAt ? t.finishedAt - t.createdAt : 0);
    const durStr = durMs > 0 ? ` · 用时 ${fmtDuration(durMs)}` : '';
    metaText = `${fmtBytes(t.total)} · 已完成${durStr}`;
  } else if (status === 'paused') {
    const durStr = t.elapsedMs > 0 ? ` · 已用时 ${fmtDuration(t.elapsedMs)}` : '';
    metaText = `${fmtBytes(t.downloaded)} / ${t.total ? fmtBytes(t.total) : '未知'} · 已暂停${durStr}`;
  } else if (status === 'queued' || status === 'probing') {
    metaText = status === 'probing' ? '解析链接中…' : '排队中…';
  } else {
    const rest = t.eta ? `剩余 ${fmtEta(t.eta)}` : '';
    const dur = t.elapsedMs >= 1000 ? `已用时 ${fmtDuration(t.elapsedMs)}` : '';
    metaText = [
      `${fmtBytes(t.downloaded)} / ${t.total ? fmtBytes(t.total) : '未知'}`,
      fmtSpeed(t.speed),
      dur,
      rest,
    ].filter(Boolean).join(' · ');
  }
  if (meta.textContent !== metaText) meta.textContent = metaText;

  const pct = Math.max(0, Math.min(100, (t.progress || 0) * 100));
  el.querySelector('.fill').style.width = pct.toFixed(1) + '%';

  // 分片进度条
  const segsBox = el.querySelector('.segs');
  const segList = t.segments || [];
  if (segList.length > 1) {
    segsBox.style.display = 'flex';
    if (segsBox.children.length !== segList.length) {
      segsBox.innerHTML = segList.map(() => '<i><b></b></i>').join('');
    }
    segList.forEach((s, i) => {
      const bar = segsBox.children[i]?.firstElementChild;
      if (!bar) return;
      const len = s.end - s.start + 1;
      const p = len > 0 ? Math.min(1, s.downloaded / len) : 0;
      bar.style.width = (p * 100).toFixed(1) + '%';
    });
  } else {
    segsBox.style.display = 'none';
    if (segsBox.children.length) segsBox.innerHTML = '';
  }

  const pctEl = el.querySelector('.task-pct');
  const pctText = status === 'completed' ? '100' : pct.toFixed(pct > 0 && pct < 10 ? 1 : 0);
  pctEl.innerHTML = `${pctText}<small>%</small>`;

  const toggle = el.querySelector('[data-act="toggle"]');
  const running = status === 'downloading' || status === 'probing' || status === 'queued';
  toggle.innerHTML = running ? ICONS.pause : (status === 'completed' ? ICONS.retry : ICONS.play);
  toggle.title = running ? '暂停' : (status === 'completed' ? '重新下载' : '继续');

  const openFileBtn = el.querySelector('[data-act="openFile"]');
  if (openFileBtn) openFileBtn.classList.toggle('hidden', status !== 'completed');
  const refreshBtn = el.querySelector('[data-act="refreshUrl"]');
  if (refreshBtn) refreshBtn.classList.toggle('hidden', !(status === 'paused' || status === 'error'));
}

function visible(t) {
  if (state.filter === 'active' && !['downloading', 'probing', 'queued', 'paused', 'error'].includes(t.status)) return false;
  if (state.filter === 'done' && t.status !== 'completed') return false;
  if (['Video', 'Compressed', 'Programs', 'Documents'].includes(state.filter) && t.category !== state.filter) return false;
  if (state.query) {
    const q = state.query.toLowerCase();
    if (!t.name.toLowerCase().includes(q) && !t.url.toLowerCase().includes(q)) return false;
  }
  return true;
}

function renderTasks() {
  const list = $('#task-list');
  const shown = state.tasks.filter(visible);
  const seen = new Set();

  shown.forEach((t, i) => {
    seen.add(t.id);
    let el = state.nodes.get(t.id);
    if (!el) {
      el = createNode(t);
      state.nodes.set(t.id, el);
      el.addEventListener('click', onTaskAction);
      el.addEventListener('dblclick', (e) => {
        if (e.target.closest('[data-act]')) return;
        openDetailModal(t.id);
      });
    }
    updateNode(el, t);
    if (list.children[i] !== el) list.insertBefore(el, list.children[i] || null);
  });

  for (const [id, el] of state.nodes) {
    if (!seen.has(id)) {
      el.remove();
      state.nodes.delete(id);
    }
  }

  $('#empty-state').classList.toggle('hidden', shown.length > 0);
  renderStats();
  renderDetailModal();
}

function renderStats() {
  const active = state.tasks.filter((t) => t.status === 'downloading');
  const totalSpeed = active.reduce((a, t) => a + (t.speed || 0), 0);
  const allBytes = state.tasks.reduce((a, t) => a + (t.downloaded || 0), 0);
  const done = state.tasks.filter((t) => t.status === 'completed').length;

  $('#stat-speed').textContent = fmtSpeed(totalSpeed);
  $('#stat-active').textContent = String(active.length);
  $('#stat-active-sub').textContent = active.length
    ? active.length + ' 个任务正在跑，' + state.tasks.filter((t) => t.status === 'queued').length + ' 个排队'
    : '当前无下载任务';
  $('#stat-total').textContent = fmtBytes(allBytes);
  $('#stat-total-sub').textContent = '累计完成 ' + done + ' 个任务';
  $('#rail-active').textContent = String(state.tasks.filter((t) => ['downloading', 'probing'].includes(t.status)).length);

  const conc = state.settings ? state.settings.maxConcurrent : 3;
  $('#pill-concurrency').textContent = `${active.length} / ${conc} 并发`;

  state.history.push(totalSpeed);
  state.history.shift();
  const max = Math.max(...state.history, 1);
  const spark = $('#spark');
  if (spark.children.length !== state.history.length) {
    spark.innerHTML = state.history.map(() => '<i></i>').join('');
  }
  state.history.forEach((v, i) => {
    const h = Math.max(2, (v / max) * 26);
    spark.children[i].style.height = h + 'px';
  });

  const running = state.tasks.filter((t) => ['downloading', 'probing'].includes(t.status)).length;
  const queued = state.tasks.filter((t) => t.status === 'queued').length;
  $('#queue-hint').textContent = running || queued
    ? `${running} 个下载中 · ${queued} 个排队`
    : (state.tasks.length ? '全部完成' : '等待任务…');
}

/* ---------------- 任务操作 ---------------- */

async function onTaskAction(e) {
  const btn = e.target.closest('[data-act]');
  if (!btn) return;
  const el = btn.closest('.task');
  const id = el.dataset.id;
  const task = state.tasks.find((t) => t.id === id);
  if (!task) return;
  const act = btn.dataset.act;

  try {
    if (act === 'toggle') {
      if (['downloading', 'probing', 'queued'].includes(task.status)) {
        await invoke('pause_task', { id });
      } else {
        await invoke('resume_task', { id });
      }
    } else if (act === 'open') {
      await invoke('open_task', { id });
    } else if (act === 'detail') {
      openDetailModal(id);
    } else if (act === 'openFile') {
      await invoke('open_file', { id });
    } else if (act === 'refreshUrl') {
      openRefreshModal(task);
    } else if (act === 'remove') {
      const del = task.status === 'completed'
        ? confirm('同时删除已下载的文件？')
        : false;
      await invoke('remove_task', { id, deleteFile: del });
      state.nodes.get(id)?.remove();
      state.nodes.delete(id);
      state.tasks = state.tasks.filter((t) => t.id !== id);
      renderTasks();
    }
  } catch (err) {
    toast(String(err), 'err');
  }
}

/* ---------------- 指标 / 事件 ---------------- */

function syncSeenAndAutoOpen(tasks) {
  if (!state.booted) {
    tasks.forEach((t) => state.seenIds.add(t.id));
    state.booted = true;
    return;
  }
  let newestActive = null;
  for (const t of tasks) {
    if (!state.seenIds.has(t.id)) {
      state.seenIds.add(t.id);
      if (!newestActive && ['queued', 'probing', 'downloading'].includes(t.status)) {
        newestActive = t;
      }
    }
  }
  if (newestActive) {
    openDetailModal(newestActive.id);
  }
}

async function refresh() {
  try {
    state.tasks = await invoke('list_tasks');
    syncSeenAndAutoOpen(state.tasks);
    renderTasks();
  } catch (e) {
    console.warn(e);
  }
}

async function initEvents() {
  await listen('tasks', (evt) => {
    state.tasks = evt.payload;
    syncSeenAndAutoOpen(state.tasks);
    renderTasks();
  });
  await listen('completed', (evt) => {
    const t = state.tasks.find((x) => x.id === evt.payload);
    toast('下载完成：' + (t ? t.name : ''), 'ok');
  });
  await listen('clipboard-url', (evt) => {
    if (evt.payload) {
      openAdd(evt.payload);
      toast('检测到剪贴板下载链接', 'ok');
    }
  });
  await listen('open-add', () => openAdd());
  await listen('after-done', (evt) => {
    if (evt.payload === 'shutdown') {
      toast('全部任务已完成，系统将在 60 秒后关机（cmd 运行 shutdown /a 可取消）', 'err');
    }
  });
}

/* ---------------- IDM 风格下载详情面板 ---------------- */

let detailTaskId = null;
let detailShowThreads = true;

function openDetailModal(id) {
  detailTaskId = id;
  const s = state.settings || {};
  if ($('#d-limit-on')) $('#d-limit-on').checked = (s.speedLimitKb || 0) > 0;
  if ($('#d-limit-kb')) $('#d-limit-kb').value = s.speedLimitKb || 0;
  if ($('#d-after-done')) $('#d-after-done').value = s.afterDone || 'none';
  $('#modal-detail').classList.remove('hidden');
  renderDetailModal();
}

function closeDetailModal() {
  detailTaskId = null;
  $('#modal-detail').classList.add('hidden');
}

function renderDetailModal() {
  if (!detailTaskId || $('#modal-detail').classList.contains('hidden')) return;
  const t = state.tasks.find((x) => x.id === detailTaskId);
  if (!t) {
    closeDetailModal();
    return;
  }

  const pct = t.status === 'completed' ? 100 : Math.max(0, Math.min(100, (t.progress || 0) * 100));
  $('#detail-title').textContent = `${pct.toFixed(0)}% ${t.name}`;
  $('#detail-url').textContent = t.url;
  $('#detail-url').title = t.url;

  const statusMap = {
    queued: '排队等待中…',
    probing: '正在连接并解析链接…',
    downloading: '正在接收数据…',
    paused: '已暂停',
    completed: '下载完成',
    error: '失败：' + (t.error || '未知错误'),
  };
  $('#d-status').textContent = statusMap[t.status] || t.status;
  $('#d-size').textContent = t.total ? fmtBytes(t.total) : '未知';

  const durMs = t.elapsedMs > 0
    ? t.elapsedMs
    : (t.finishedAt && t.createdAt && t.finishedAt > t.createdAt ? t.finishedAt - t.createdAt : 0);
  $('#d-elapsed').textContent = durMs > 0 ? fmtDuration(durMs) : '--';
  $('#d-downloaded').textContent = `${fmtBytes(t.downloaded)} (${pct.toFixed(2)} %)`;
  $('#d-speed').textContent = t.status === 'downloading' ? fmtSpeed(t.speed) : '0 B/s';
  $('#d-eta').textContent = t.status === 'completed'
    ? '0 秒'
    : (t.status === 'downloading' && t.eta ? fmtEta(t.eta) : '--');
  $('#d-resume').textContent = t.supportsRanges || t.isHls ? '能够' : '不支持';
  $('#d-bar-fill').style.width = pct.toFixed(2) + '%';

  const running = ['downloading', 'probing', 'queued'].includes(t.status);
  $('#d-pause-resume').textContent = running ? '暂停' : (t.status === 'completed' ? '重新下载' : '继续');

  // 线程进度条与列表
  const segList = t.segments || [];
  const segsBar = $('#d-segs-bar');
  if (segsBar.children.length !== Math.max(1, segList.length)) {
    const count = Math.max(1, segList.length);
    segsBar.innerHTML = Array.from({ length: count }, () => '<i><b></b></i>').join('');
  }
  const tbody = $('#d-threads-body');
  if (!segList.length) {
    segsBar.children[0].firstElementChild.style.width = pct.toFixed(1) + '%';
    tbody.innerHTML = `<tr><td>1</td><td>${fmtBytes(t.downloaded)}</td><td>${pct.toFixed(1)}%</td><td>${escapeHtml(statusMap[t.status] || '')}</td></tr>`;
  } else {
    const rows = [];
    segList.forEach((s, i) => {
      const len = s.end >= s.start ? (s.end - s.start + 1) : 0;
      const sp = len > 0 ? Math.min(1, s.downloaded / len) : (t.status === 'completed' ? 1 : 0);
      const bar = segsBar.children[i]?.firstElementChild;
      if (bar) bar.style.width = (sp * 100).toFixed(1) + '%';
      const done = sp >= 0.999 || t.status === 'completed';
      const info = done
        ? '已完成'
        : t.status === 'downloading'
          ? (s.downloaded > 0 ? '正在接收数据…' : '正在连接…')
          : t.status === 'paused'
            ? '已暂停'
            : (statusMap[t.status] || '');
      const dlText = t.isHls ? `${s.downloaded} / ${len} 片` : fmtBytes(s.downloaded);
      rows.push(`<tr><td>${i + 1}</td><td>${dlText}</td><td>${(sp * 100).toFixed(1)}%</td><td>${escapeHtml(info)}</td></tr>`);
    });
    tbody.innerHTML = rows.join('');
  }
}

/* ---------------- 刷新下载地址 ---------------- */

let refreshTargetId = null;

function openRefreshModal(task) {
  refreshTargetId = task.id;
  $('#refresh-task-info').textContent = `任务：${task.name}（已下载 ${fmtBytes(task.downloaded)}）`;
  $('#refresh-url').value = task.url || '';
  $('#refresh-referer').value = '';
  $('#refresh-cookie').value = '';
  $('#modal-refresh').classList.remove('hidden');
  setTimeout(() => $('#refresh-url').select(), 60);
}

function closeRefreshModal() {
  refreshTargetId = null;
  $('#modal-refresh').classList.add('hidden');
}

async function submitRefreshUrl() {
  if (!refreshTargetId) return;
  const newUrl = $('#refresh-url').value.trim();
  if (!newUrl) { toast('请输入新的下载地址', 'err'); return; }
  try {
    await invoke('refresh_task_url', {
      id: refreshTargetId,
      newUrl,
      referer: $('#refresh-referer').value.trim() || null,
      cookie: $('#refresh-cookie').value.trim() || null,
    });
    toast('已更新链接并继续下载', 'ok');
    closeRefreshModal();
    refresh();
  } catch (e) {
    toast(String(e), 'err');
  }
}

/* ---------------- 新建下载 ---------------- */

function openAdd(prefill) {
  $('#add-urls').value = prefill || '';
  if (state.settings) $('#add-dir').value = state.settings.saveDir;
  if (state.settings) $('#add-segments').value = state.settings.maxSegments;
  if ($('#add-filename')) $('#add-filename').value = '';
  if ($('#add-referer')) $('#add-referer').value = '';
  if ($('#add-cookie')) $('#add-cookie').value = '';
  if ($('#add-ua')) $('#add-ua').value = '';
  $('#modal-add').classList.remove('hidden');
  setTimeout(() => $('#add-urls').focus(), 60);
}

function closeAdd() {
  $('#modal-add').classList.add('hidden');
}

async function submitAdd() {
  const raw = $('#add-urls').value.trim();
  if (!raw) {
    toast('请先粘贴下载链接', 'err');
    return;
  }
  const urls = raw.split(/\s+/).filter((u) => /^(https?|ftp):\/\//i.test(u));
  if (!urls.length) {
    toast('没有识别到有效链接', 'err');
    return;
  }
  const dir = $('#add-dir').value.trim();
  const seg = parseInt($('#add-segments').value, 10) || 8;
  const filename = urls.length === 1 ? ($('#add-filename')?.value.trim() || null) : null;
  const referer = $('#add-referer')?.value.trim() || null;
  const cookie = $('#add-cookie')?.value.trim() || null;
  const userAgent = $('#add-ua')?.value.trim() || null;
  const customDir = state.settings && dir === state.settings.saveDir ? null : (dir || null);

  let ok = 0;
  for (const u of urls) {
    try {
      await invoke('add_download', {
        url: u,
        saveDir: customDir,
        segments: seg,
        filename,
        referer,
        cookie,
        userAgent,
      });
      ok++;
    } catch (err) {
      toast(String(err), 'err');
    }
  }
  if (ok) {
    toast(`已加入 ${ok} 个下载任务`, 'ok');
    closeAdd();
    refresh();
  }
}

/* ---------------- 站点抓取 ---------------- */

function renderScrape() {
  const box = $('#scrape-list');
  box.innerHTML = state.scrape.map((it, i) => `
    <div class="scrape-item" data-i="${i}">
      <input type="checkbox" checked data-i="${i}" />
      <div>
        <div class="scrape-name">${escapeHtml(it.name)}</div>
        <div class="scrape-url">${escapeHtml(it.url)}</div>
      </div>
      <span class="scrape-kind">${it.kind}</span>
    </div>`).join('');
  $('#scrape-bar').classList.toggle('hidden', state.scrape.length === 0);
  $('#scrape-empty').classList.toggle('hidden', state.scrape.length > 0);
  $('#scrape-count').textContent = `${state.scrape.length} 个资源`;
}

function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

async function doScrape() {
  const url = $('#scrape-url').value.trim();
  if (!url) { toast('请输入页面地址', 'err'); return; }
  const filter = $('#scrape-filter').value.trim();
  const btn = $('#btn-scrape');
  btn.disabled = true;
  btn.textContent = '抓取中…';
  try {
    const items = await invoke('scrape_page', { url, filter });
    state.scrape = items;
    renderScrape();
    toast(items.length ? `抓到 ${items.length} 个资源` : '没有匹配到资源', items.length ? 'ok' : '');
  } catch (e) {
    toast(String(e), 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = '开始抓取';
  }
}

async function addScraped() {
  const checked = Array.from(document.querySelectorAll('#scrape-list input:checked'))
    .map((c) => state.scrape[parseInt(c.dataset.i, 10)])
    .filter(Boolean);
  if (!checked.length) { toast('请先勾选资源', 'err'); return; }
  try {
    const n = await invoke('add_batch', {
      urls: checked.map((c) => c.url),
      saveDir: null,
      segments: state.settings ? state.settings.maxSegments : 8,
      source: 'scrape',
    });
    toast(`已加入 ${n} 个任务`, 'ok');
    refresh();
  } catch (e) {
    toast(String(e), 'err');
  }
}

/* ---------------- 设置 ---------------- */

async function loadSettings() {
  try {
    state.settings = await invoke('get_settings');
  } catch {
    state.settings = null;
  }
  const s = state.settings || {};
  $('#set-dir').value = s.saveDir || '';
  $('#set-concurrent').value = s.maxConcurrent || 3;
  $('#val-concurrent').textContent = s.maxConcurrent || 3;
  $('#set-segments').value = s.maxSegments || 8;
  $('#val-segments').textContent = s.maxSegments || 8;
  $('#set-limit').value = s.speedLimitKb || 0;
  $('#val-limit').textContent = s.speedLimitKb ? s.speedLimitKb + ' KB/s' : '不限';
  $('#set-bridge').checked = !!s.bridgeEnabled;
  $('#set-port').value = s.bridgePort || 17800;
  $('#bridge-port-hint').textContent = s.bridgePort || 17800;
  if ($('#set-autocat')) $('#set-autocat').checked = !!s.autoCategorize;
  if ($('#set-proxy')) $('#set-proxy').value = s.proxy || '';
  if ($('#set-ua')) $('#set-ua').value = s.userAgent || '';
  if ($('#set-autostart')) $('#set-autostart').checked = !!s.autoStart;
  if ($('#set-tray')) $('#set-tray').checked = s.minimizeToTray !== false;
  if ($('#set-clipboard')) $('#set-clipboard').checked = !!s.clipboardWatch;
  if ($('#set-after-done')) $('#set-after-done').value = s.afterDone || 'none';
  refreshBridge();
}

async function saveSettings() {
  const settings = {
    saveDir: $('#set-dir').value.trim(),
    maxConcurrent: parseInt($('#set-concurrent').value, 10),
    maxSegments: parseInt($('#set-segments').value, 10),
    speedLimitKb: parseInt($('#set-limit').value, 10),
    bridgeEnabled: $('#set-bridge').checked,
    bridgePort: parseInt($('#set-port').value, 10) || 17800,
    timeoutSecs: 30,
    autoCategorize: !!$('#set-autocat')?.checked,
    proxy: $('#set-proxy')?.value.trim() || '',
    userAgent: $('#set-ua')?.value.trim() || '',
    minimizeToTray: !!$('#set-tray')?.checked,
    clipboardWatch: !!$('#set-clipboard')?.checked,
    afterDone: $('#set-after-done')?.value || 'none',
    autoStart: !!$('#set-autostart')?.checked,
  };
  try {
    state.settings = await invoke('set_settings', { settings });
    toast('设置已保存', 'ok');
    $('#bridge-port-hint').textContent = state.settings.bridgePort;
    refreshBridge();
  } catch (e) {
    toast(String(e), 'err');
  }
}

async function refreshBridge() {
  try {
    const st = await invoke('bridge_status');
    const el = $('#bridge-status');
    if (st.running) {
      el.textContent = `运行中 · 127.0.0.1:${st.port}`;
      el.classList.remove('off');
      $('#status-bridge').textContent = `接管服务：127.0.0.1:${st.port} 运行中`;
      $('#bridge-port-hint').textContent = st.port;
    } else {
      el.textContent = '未启动';
      el.classList.add('off');
      $('#status-bridge').textContent = '接管服务：未启动';
    }
  } catch { /* ignore */ }
}

/* ---------------- 视图切换 ---------------- */

function switchView(name) {
  $$('.rail-item').forEach((b) => b.classList.toggle('active', b.dataset.view === name));
  $$('.view').forEach((v) => v.classList.add('hidden'));
  $('#view-' + name).classList.remove('hidden');
}

/* ---------------- 初始化 ---------------- */

function bindUI() {
  $$('.rail-item').forEach((b) => b.addEventListener('click', () => switchView(b.dataset.view)));

  $('#btn-min')?.addEventListener('click', () => getWin?.().minimize());
  $('#btn-max')?.addEventListener('click', () => getWin?.().toggleMaximize());
  $('#btn-close')?.addEventListener('click', () => getWin?.().close());

  $('#btn-add').addEventListener('click', () => openAdd());
  $('#btn-add-empty').addEventListener('click', () => openAdd());
  $('#btn-pause-all')?.addEventListener('click', async () => {
    const n = await invoke('pause_all');
    toast(n ? `已暂停 ${n} 个任务` : '没有正在下载的任务');
    refresh();
  });
  $('#btn-resume-all')?.addEventListener('click', async () => {
    const n = await invoke('resume_all');
    toast(n ? `已恢复 ${n} 个任务` : '没有可恢复的任务', n ? 'ok' : '');
    refresh();
  });
  $('#btn-clear-done')?.addEventListener('click', async () => {
    const n = await invoke('clear_completed');
    toast(n ? `已清理 ${n} 条已完成记录` : '没有已完成记录');
    refresh();
  });
  $('#refresh-close')?.addEventListener('click', closeRefreshModal);
  $('#refresh-cancel')?.addEventListener('click', closeRefreshModal);
  $('#refresh-confirm')?.addEventListener('click', submitRefreshUrl);
  $('#modal-refresh')?.addEventListener('click', (e) => {
    if (e.target.id === 'modal-refresh') closeRefreshModal();
  });

  // IDM 下载详情面板交互
  $('#detail-close')?.addEventListener('click', closeDetailModal);
  $('#d-close-btn')?.addEventListener('click', closeDetailModal);
  $('#modal-detail')?.addEventListener('click', (e) => {
    if (e.target.id === 'modal-detail') closeDetailModal();
  });
  $$('#detail-tabs .d-tab').forEach((tab) => {
    tab.addEventListener('click', () => {
      $$('#detail-tabs .d-tab').forEach((x) => x.classList.remove('active'));
      tab.classList.add('active');
      const k = tab.dataset.dtab;
      ['status', 'limit', 'done'].forEach((p) => {
        $('#dpane-' + p)?.classList.toggle('hidden', p !== k);
      });
    });
  });
  $('#d-toggle-threads')?.addEventListener('click', () => {
    detailShowThreads = !detailShowThreads;
    $('#d-threads-box')?.classList.toggle('hidden', !detailShowThreads);
    $('#d-toggle-threads').textContent = detailShowThreads ? '<< 隐藏细节' : '展开细节 >>';
  });
  $('#d-open-folder')?.addEventListener('click', async () => {
    if (detailTaskId) await invoke('open_task', { id: detailTaskId });
  });
  $('#d-pause-resume')?.addEventListener('click', async () => {
    if (!detailTaskId) return;
    const t = state.tasks.find((x) => x.id === detailTaskId);
    if (!t) return;
    if (['downloading', 'probing', 'queued'].includes(t.status)) {
      await invoke('pause_task', { id: detailTaskId });
    } else {
      await invoke('resume_task', { id: detailTaskId });
    }
  });
  $('#d-limit-apply')?.addEventListener('click', async () => {
    const on = $('#d-limit-on')?.checked;
    const kb = on ? (parseInt($('#d-limit-kb')?.value, 10) || 0) : 0;
    const next = { ...(state.settings || {}), speedLimitKb: kb };
    try {
      state.settings = await invoke('set_settings', { settings: next });
      await loadSettings();
      toast(kb > 0 ? `已限速 ${kb} KB/s` : '已取消限速', 'ok');
    } catch (e) { toast(String(e), 'err'); }
  });
  $('#d-done-apply')?.addEventListener('click', async () => {
    const act = $('#d-after-done')?.value || 'none';
    const next = { ...(state.settings || {}), afterDone: act };
    try {
      state.settings = await invoke('set_settings', { settings: next });
      await loadSettings();
      toast('已完成动作已保存', 'ok');
    } catch (e) { toast(String(e), 'err'); }
  });
  $('#modal-close').addEventListener('click', closeAdd);
  $('#add-cancel').addEventListener('click', closeAdd);
  $('#add-confirm').addEventListener('click', submitAdd);
  $('#modal-add').addEventListener('click', (e) => {
    if (e.target.id === 'modal-add') closeAdd();
  });

  $('#add-pick').addEventListener('click', async () => {
    try {
      const p = await invoke('pick_directory', { current: $('#add-dir').value });
      if (p) $('#add-dir').value = p;
    } catch (e) { toast(String(e), 'err'); }
  });

  $('#btn-pick-dir').addEventListener('click', async () => {
    try {
      const p = await invoke('pick_directory', { current: $('#set-dir').value });
      if (p) $('#set-dir').value = p;
    } catch (e) { toast(String(e), 'err'); }
  });

  $('#search').addEventListener('input', (e) => {
    state.query = e.target.value.trim();
    renderTasks();
  });

  $$('#filter-tabs .seg-item').forEach((b) =>
    b.addEventListener('click', () => {
      $$('#filter-tabs .seg-item').forEach((x) => x.classList.remove('active'));
      b.classList.add('active');
      state.filter = b.dataset.filter;
      renderTasks();
    })
  );

  $('#btn-scrape').addEventListener('click', doScrape);
  $('#btn-scrape-add').addEventListener('click', addScraped);
  $('#scrape-check-all').addEventListener('click', () => {
    const boxes = $$('#scrape-list input[type="checkbox"]');
    const allOn = boxes.every((b) => b.checked);
    boxes.forEach((b) => (b.checked = !allOn));
  });

  ['#set-concurrent', '#set-segments', '#set-limit'].forEach((sel) => {
    $(sel).addEventListener('input', (e) => {
      if (sel === '#set-concurrent') $('#val-concurrent').textContent = e.target.value;
      if (sel === '#set-segments') $('#val-segments').textContent = e.target.value;
      if (sel === '#set-limit') $('#val-limit').textContent = e.target.value === '0' ? '不限' : e.target.value + ' KB/s';
    });
  });

  $('#btn-save-settings').addEventListener('click', saveSettings);
  $('#btn-bridge-restart').addEventListener('click', async () => {
    const port = parseInt($('#set-port').value, 10) || 17800;
    try {
      await invoke('restart_bridge', { port });
      toast('接管服务已重启', 'ok');
      refreshBridge();
    } catch (e) {
      toast(String(e), 'err');
    }
  });

  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') {
      if (!$('#modal-add').classList.contains('hidden')) closeAdd();
      if (!$('#modal-refresh').classList.contains('hidden')) closeRefreshModal();
      if (!$('#modal-detail').classList.contains('hidden')) closeDetailModal();
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'n') {
      e.preventDefault();
      openAdd();
    }
  });
}

async function boot() {
  bindUI();
  await loadSettings();
  await initEvents();
  await refresh();
  // 兜底轮询：事件丢失时也不会卡住界面
  setInterval(() => {
    if (!TAURI) return;
    if (document.hidden) return;
  }, 2000);
}

/* ---------------- 非 Tauri 环境（浏览器预览）用的假数据 ---------------- */

const mockTasks = [
  {
    id: 'm1', url: 'https://example.com/ubuntu-24.04.iso', name: 'ubuntu-24.04.1-desktop-amd64.iso',
    savePath: 'C:/Users/Downloads/ubuntu.iso', total: 5_800_000_000, downloaded: 3_100_000_000,
    speed: 12_400_000, eta: 218, progress: 0.534, status: 'downloading', error: null,
    segmentCount: 8, supportsRanges: true, source: 'browser', createdAt: 0, finishedAt: null,
    segments: Array.from({ length: 8 }, (_, i) => ({ start: i * 725_000_000, end: (i + 1) * 725_000_000 - 1, downloaded: i < 4 ? 725_000_000 : i === 4 ? 380_000_000 : 0 })),
  },
  {
    id: 'm2', url: 'https://example.com/movie.mp4', name: 'Interstellar.2014.2160p.UHD.BluRay.x265.mp4',
    savePath: 'C:/Users/Downloads/movie.mp4', total: 24_000_000_000, downloaded: 8_600_000_000,
    speed: 6_800_000, eta: 2264, progress: 0.358, status: 'downloading', error: null,
    segmentCount: 8, supportsRanges: true, source: 'scrape', createdAt: 0, finishedAt: null,
    segments: Array.from({ length: 8 }, (_, i) => ({ start: i * 3_000_000_000, end: (i + 1) * 3_000_000_000 - 1, downloaded: i < 2 ? 3_000_000_000 : i === 2 ? 2_600_000_000 : 0 })),
  },
  {
    id: 'm3', url: 'https://example.com/archive.zip', name: '设计素材合集_2026.zip',
    savePath: 'C:/Users/Downloads/archive.zip', total: 1_240_000_000, downloaded: 1_240_000_000,
    speed: 0, eta: null, progress: 1, status: 'completed', error: null,
    segmentCount: 6, supportsRanges: true, source: 'manual', createdAt: 0, finishedAt: 0,
    segments: Array.from({ length: 6 }, (_, i) => ({ start: i * 206_000_000, end: (i + 1) * 206_000_000 - 1, downloaded: 206_000_000 })),
  },
  {
    id: 'm4', url: 'ftp://ftp.example.com/pub/data.tar.gz', name: 'dataset-2026-12.tar.gz',
    savePath: 'C:/Users/Downloads/data.tar.gz', total: 740_000_000, downloaded: 120_000_000,
    speed: 0, eta: null, progress: 0.162, status: 'paused', error: null,
    segmentCount: 1, supportsRanges: false, source: 'ftp', createdAt: 0, finishedAt: null,
    segments: [{ start: 0, end: 739_999_999, downloaded: 120_000_000 }],
  },
];

function mockInvoke(cmd, args) {
  if (cmd === 'list_tasks') return Promise.resolve(mockTasks);
  if (cmd === 'get_settings') return Promise.resolve({
    saveDir: 'C:/Users/86150/Downloads', maxConcurrent: 3, maxSegments: 8,
    speedLimitKb: 0, bridgeEnabled: true, bridgePort: 17800, timeoutSecs: 30,
  });
  if (cmd === 'bridge_status') return Promise.resolve({ running: true, port: 17800, url: 'http://127.0.0.1:17800/ping' });
  if (cmd === 'scrape_page') return Promise.resolve([
    { url: 'https://example.com/a.mp4', name: 'a.mp4', ext: 'mp4', kind: 'video' },
    { url: 'https://example.com/b.zip', name: 'b.zip', ext: 'zip', kind: 'archive' },
  ]);
  return Promise.resolve(null);
}

boot();

/* 预览模式下让进度条动起来 */
if (!TAURI) {
  setInterval(() => {
    mockTasks.forEach((t) => {
      if (t.status !== 'downloading') return;
      t.downloaded = Math.min(t.total, t.downloaded + t.speed * 0.25);
      t.progress = t.downloaded / t.total;
      t.eta = (t.total - t.downloaded) / t.speed;
      const remain = t.total - t.downloaded;
      t.segments.forEach((s, i) => {
        const len = s.end - s.start + 1;
        const share = remain / t.segments.filter((x) => x.downloaded < x.end - x.start + 1).length || 0;
        s.downloaded = Math.min(len, s.downloaded + share * 0.25 / 3);
      });
    });
    renderTasks();
  }, 250);
}