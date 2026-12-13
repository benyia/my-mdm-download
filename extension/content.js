/* MDM 悬浮嗅探条 —— 类似 IDM 的“下载该视频”悬浮控件 */

(function () {
  if (window.__MDM_FLOAT_INIT__) return;
  window.__MDM_FLOAT_INIT__ = true;

  let dismissed = false;
  let expanded = false;
  let mediaItems = [];
  let root = null;

  function fmtSize(n) {
    if (!n || n <= 0) return '';
    const u = ['B', 'KB', 'MB', 'GB'];
    let i = 0, v = n;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return (i === 0 ? Math.round(v) : v.toFixed(1)) + ' ' + u[i];
  }

  function ensureRoot() {
    if (root) return root;
    const host = document.createElement('div');
    host.id = 'mdm-float-host';
    host.style.cssText = 'position:fixed;top:16px;right:16px;z-index:2147483647;font-family:"Segoe UI","Microsoft YaHei",system-ui,sans-serif;';
    const shadow = host.attachShadow({ mode: 'open' });
    shadow.innerHTML = `
      <style>
        .pill{display:flex;align-items:center;gap:8px;padding:7px 12px;border-radius:999px;
          background:rgba(16,18,30,.92);color:#eef1fa;border:1px solid rgba(139,123,255,.45);
          box-shadow:0 10px 30px rgba(0,0,0,.45);backdrop-filter:blur(12px);font-size:12px;cursor:pointer;user-select:none}
        .dot{width:8px;height:8px;border-radius:50%;background:#46e59b;box-shadow:0 0 10px #46e59b}
        .close{margin-left:4px;opacity:.6;padding:0 4px;font-size:14px;line-height:1}
        .close:hover{opacity:1;color:#ff6b81}
        .panel{margin-top:8px;width:320px;max-height:280px;overflow:auto;border-radius:14px;
          background:rgba(14,16,26,.96);color:#eef1fa;border:1px solid rgba(255,255,255,.14);
          box-shadow:0 18px 48px rgba(0,0,0,.55);padding:8px}
        .item{display:flex;align-items:center;gap:8px;padding:7px 8px;border-radius:9px;font-size:11.5px}
        .item:hover{background:rgba(255,255,255,.07)}
        .tag{font-size:10px;padding:2px 6px;border-radius:6px;background:rgba(139,123,255,.22);color:#b7aaff;flex-shrink:0}
        .name{flex:1;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
        .dl{border:0;border-radius:7px;padding:4px 9px;font-size:11px;color:#fff;cursor:pointer;flex-shrink:0;
          background:linear-gradient(135deg,#8b7bff,#4ba8ff)}
        .dl:disabled{opacity:.5;cursor:default}
      </style>
      <div id="box"></div>
    `;
    document.documentElement.appendChild(host);
    root = shadow.getElementById('box');
    return root;
  }

  function render() {
    if (dismissed || !mediaItems.length) {
      if (root) root.innerHTML = '';
      return;
    }
    const box = ensureRoot();
    box.innerHTML = `
      <div class="pill" id="toggle">
        <span class="dot"></span>
        <span>MDM 嗅探到 ${mediaItems.length} 个媒体</span>
        <span class="close" id="dismiss" title="隐藏">×</span>
      </div>
      ${expanded ? `
        <div class="panel">
          ${mediaItems.map((it, idx) => `
            <div class="item">
              <span class="tag">${it.kind}</span>
              <span class="name" title="${it.url.replace(/"/g, '&quot;')}">${it.name}${it.size ? ' (' + fmtSize(it.size) + ')' : ''}</span>
              <button class="dl" data-i="${idx}">下载</button>
            </div>
          `).join('')}
        </div>
      ` : ''}
    `;

    box.querySelector('#dismiss').addEventListener('click', (e) => {
      e.stopPropagation();
      dismissed = true;
      render();
    });
    box.querySelector('#toggle').addEventListener('click', () => {
      expanded = !expanded;
      render();
    });
    box.querySelectorAll('.dl').forEach((btn) => {
      btn.addEventListener('click', (e) => {
        const idx = parseInt(e.currentTarget.dataset.i, 10);
        const it = mediaItems[idx];
        if (!it) return;
        btn.disabled = true;
        btn.textContent = '发送中…';
        chrome.runtime.sendMessage(
          { type: 'download-media', url: it.url, name: it.name, isHls: it.isHls, referer: location.href },
          (res) => {
            btn.textContent = res && res.ok ? '已入队' : '未连MDM';
            setTimeout(() => { btn.disabled = false; btn.textContent = '下载'; }, 2000);
          }
        );
      });
    });
  }

  chrome.runtime.onMessage.addListener((msg) => {
    if (msg && msg.type === 'mdm-media-list') {
      mediaItems = msg.items || [];
      render();
    }
  });
})();
