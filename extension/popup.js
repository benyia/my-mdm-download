const $ = (id) => document.getElementById(id);

async function load() {
  const c = await chrome.storage.local.get({ port: 17800, autoCapture: true, floatBar: true });
  $('port').value = c.port;
  $('auto').checked = c.autoCapture;
  $('floatBar').checked = c.floatBar;
  check();
  loadMedia();
}

async function check() {
  const port = parseInt($('port').value, 10) || 17800;
  try {
    const res = await fetch(`http://127.0.0.1:${port}/ping`, { cache: 'no-store' });
    const data = await res.json();
    $('status').textContent = data.ok ? `已连接 MDM v${data.version || '0.2'}（${port}）` : '服务响应异常';
    $('status').className = 'status ' + (data.ok ? 'on' : 'off');
  } catch {
    $('status').textContent = '未连接：请先启动 MDM';
    $('status').className = 'status off';
  }
}

function loadMedia() {
  chrome.runtime.sendMessage({ type: 'get-media' }, (res) => {
    const items = (res && res.items) || [];
    $('m-count').textContent = String(items.length);
    const list = $('media-list');
    if (!items.length) {
      list.innerHTML = '<div style="font-size:11px;color:rgba(238,241,250,.4);padding:4px 0">播放网页视频/音频后会自动出现在这里</div>';
      return;
    }
    list.innerHTML = items.map((it, i) => `
      <div class="m-item">
        <span class="m-tag">${it.kind}</span>
        <span class="m-name" title="${it.url.replace(/"/g, '&quot;')}">${it.name}</span>
        <button class="m-btn" data-i="${i}">下载</button>
      </div>
    `).join('');
    list.querySelectorAll('.m-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        const it = items[parseInt(btn.dataset.i, 10)];
        if (!it) return;
        btn.disabled = true;
        btn.textContent = '…';
        chrome.runtime.sendMessage(
          { type: 'download-media', url: it.url, name: it.name, isHls: it.isHls, referer: it.referer },
          (r) => {
            btn.textContent = r && r.ok ? '已入队' : '失败';
            setTimeout(() => { btn.disabled = false; btn.textContent = '下载'; }, 1800);
          }
        );
      });
    });
  });
}

$('save').addEventListener('click', async () => {
  await chrome.storage.local.set({
    port: parseInt($('port').value, 10) || 17800,
    autoCapture: $('auto').checked,
    floatBar: $('floatBar').checked,
  });
  check();
});

$('grab').addEventListener('click', () => {
  chrome.runtime.sendMessage({ type: 'grab-current-tab' }, (r) => {
    $('status').textContent = r && r.ok ? '已加入 MDM 队列' : '加入失败：' + (r ? r.error : '无响应');
    $('status').className = 'status ' + (r && r.ok ? 'on' : 'off');
  });
});

$('port').addEventListener('change', check);
load();
