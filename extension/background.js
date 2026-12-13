/* MDM 接管助手 v0.2.0 —— Cookie/UA/Referer 透传 + 网页视频流（m3u8/mp4）实时嗅探 */

const DEFAULT_PORT = 17800;
const tabMedia = new Map(); // tabId -> Map<url, { url, name, type, size, referer }>

async function getConf() {
  return chrome.storage.local.get({
    port: DEFAULT_PORT,
    autoCapture: true,
    floatBar: true,
  });
}

async function getCookieHeader(url) {
  try {
    const cookies = await chrome.cookies.getAll({ url });
    if (!cookies || !cookies.length) return '';
    return cookies.map((c) => `${c.name}=${c.value}`).join('; ');
  } catch {
    return '';
  }
}

async function sendToMDM(url, name, referer, source = 'browser') {
  const { port } = await getConf();
  const cookie = await getCookieHeader(url);
  const res = await fetch(`http://127.0.0.1:${port}/add`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    cache: 'no-store',
    body: JSON.stringify({
      url,
      name: name || null,
      referer: referer || null,
      cookie: cookie || null,
      userAgent: navigator.userAgent,
      source,
    }),
  });
  if (!res.ok) throw new Error('HTTP ' + res.status);
  const data = await res.json();
  if (!data.ok) throw new Error(data.error || '入队失败');
  return data;
}

async function ping() {
  const { port } = await getConf();
  try {
    const res = await fetch(`http://127.0.0.1:${port}/ping`, { cache: 'no-store' });
    return res.ok;
  } catch {
    return false;
  }
}

/* ---------------- 右键菜单 ---------------- */

chrome.runtime.onInstalled.addListener(() => {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: 'mdm-link',
      title: '用 MDM 下载此链接',
      contexts: ['link'],
    });
    chrome.contextMenus.create({
      id: 'mdm-media',
      title: '用 MDM 下载此媒体',
      contexts: ['video', 'audio', 'image'],
    });
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const url = info.linkUrl || info.srcUrl;
  if (!url) return;
  try {
    await sendToMDM(url, null, tab ? tab.url : '', 'browser');
  } catch (e) {
    console.warn('MDM 入队失败', e);
  }
});

/* ---------------- 接管浏览器下载 ---------------- */

chrome.downloads.onCreated.addListener(async (item) => {
  const { autoCapture } = await getConf();
  if (!autoCapture) return;
  if (!/^https?:/i.test(item.url)) return;
  if (!(await ping())) return;

  try {
    const name = item.filename ? item.filename.split(/[\\/]/).pop() : null;
    await sendToMDM(item.url, name, item.referrer || '', 'browser');
    await chrome.downloads.cancel(item.id);
    await chrome.downloads.erase({ id: item.id });
  } catch (e) {
    console.warn('MDM 接管失败，交回浏览器', e);
  }
});

/* ---------------- 网页视频/音频流嗅探 ---------------- */

function classifyMedia(url, headers) {
  const lower = url.toLowerCase();
  const pathPart = lower.split('?')[0];
  let ct = '';
  let len = 0;
  for (const h of headers || []) {
    const k = h.name.toLowerCase();
    if (k === 'content-type') ct = (h.value || '').toLowerCase();
    if (k === 'content-length') len = parseInt(h.value || '0', 10) || 0;
  }

  // HLS m3u8 播放列表
  if (
    pathPart.endsWith('.m3u8') ||
    lower.includes('.m3u8?') ||
    ct.includes('mpegurl')
  ) {
    return { kind: 'HLS', isHls: true, size: len };
  }

  // 忽略单个小 ts 切片（应下 m3u8 主列表）
  if (pathPart.endsWith('.ts') && len < 5 * 1024 * 1024) return null;

  // 直链视频 / 音频
  const isVideoExt = /\.(mp4|flv|webm|mkv|mov|m4v)$/.test(pathPart);
  const isAudioExt = /\.(mp3|m4a|flac|aac|ogg|wav)$/.test(pathPart);
  const isVideoCt = ct.startsWith('video/') && !ct.includes('mp2t');
  const isAudioCt = ct.startsWith('audio/');

  if (isVideoExt || isVideoCt) {
    if (len > 0 && len < 300 * 1024) return null; // 过滤小广告/预览片
    return { kind: 'VIDEO', isHls: false, size: len };
  }
  if (isAudioExt || isAudioCt) {
    if (len > 0 && len < 150 * 1024) return null;
    return { kind: 'AUDIO', isHls: false, size: len };
  }
  return null;
}

function guessName(url, isHls, tabTitle) {
  const cleanTitle = (tabTitle || '').replace(/[\\/:*?"<>|]+/g, '_').trim().slice(0, 60);
  if (isHls) {
    return (cleanTitle || 'video_' + Date.now()) + '.mp4';
  }
  try {
    const u = new URL(url);
    const seg = decodeURIComponent(u.pathname.split('/').pop() || '');
    if (seg && /\.[a-z0-9]{2,5}$/i.test(seg)) return seg;
  } catch { /* ignore */ }
  return (cleanTitle || 'media_' + Date.now()) + '.mp4';
}

function updateBadge(tabId) {
  const map = tabMedia.get(tabId);
  const count = map ? map.size : 0;
  chrome.action.setBadgeText({ tabId, text: count ? String(count) : '' });
  if (count) {
    chrome.action.setBadgeBackgroundColor({ tabId, color: '#7c6aff' });
  }
}

chrome.webRequest.onHeadersReceived.addListener(
  async (details) => {
    if (details.tabId < 0) return;
    if (!/^https?:/i.test(details.url)) return;
    const info = classifyMedia(details.url, details.responseHeaders);
    if (!info) return;

    let tabUrl = '';
    let tabTitle = '';
    try {
      const tab = await chrome.tabs.get(details.tabId);
      tabUrl = tab.url || '';
      tabTitle = tab.title || '';
    } catch { /* ignore */ }

    if (!tabMedia.has(details.tabId)) tabMedia.set(details.tabId, new Map());
    const map = tabMedia.get(details.tabId);
    if (map.has(details.url)) return;

    const item = {
      url: details.url,
      name: guessName(details.url, info.isHls, tabTitle),
      kind: info.kind,
      isHls: info.isHls,
      size: info.size,
      referer: tabUrl,
    };
    map.set(details.url, item);
    updateBadge(details.tabId);

    const { floatBar } = await getConf();
    if (floatBar) {
      chrome.tabs.sendMessage(details.tabId, {
        type: 'mdm-media-list',
        items: Array.from(map.values()),
      }).catch(() => {});
    }
  },
  { urls: ['http://*/*', 'https://*/*'] },
  ['responseHeaders']
);

chrome.tabs.onRemoved.addListener((tabId) => {
  tabMedia.delete(tabId);
});

chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if (changeInfo.status === 'loading') {
    tabMedia.delete(tabId);
    updateBadge(tabId);
  }
});

/* ---------------- 消息通道 ---------------- */

chrome.runtime.onMessage.addListener((msg, sender, sendResponse) => {
  if (!msg) return;

  if (msg.type === 'grab-current-tab') {
    (async () => {
      const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
      if (!tab) return sendResponse({ ok: false, error: '没有活动标签页' });
      try {
        const data = await sendToMDM(tab.url, null, '', 'browser');
        sendResponse({ ok: true, data });
      } catch (e) {
        sendResponse({ ok: false, error: String(e) });
      }
    })();
    return true;
  }

  if (msg.type === 'get-media') {
    (async () => {
      let tabId = msg.tabId;
      if (tabId == null) {
        const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
        tabId = tab ? tab.id : -1;
      }
      const map = tabMedia.get(tabId);
      sendResponse({ items: map ? Array.from(map.values()) : [] });
    })();
    return true;
  }

  if (msg.type === 'download-media') {
    (async () => {
      try {
        const referer = msg.referer || (sender.tab ? sender.tab.url : '');
        const source = msg.isHls ? 'hls' : 'browser';
        const data = await sendToMDM(msg.url, msg.name, referer, source);
        sendResponse({ ok: true, data });
      } catch (e) {
        sendResponse({ ok: false, error: String(e) });
      }
    })();
    return true;
  }
});
