const APP = 'http://127.0.0.1:47615';
async function send(path, body) {
  const { token = '' } = await chrome.storage.local.get('token');
  const r = await fetch(APP + path, { method: body ? 'POST' : 'GET', headers: { 'x-hatak-token': token, 'Content-Type': 'application/json' }, body: body && JSON.stringify(body) });
  if (!r.ok) throw new Error((await r.json()).error);
}
function badge(text) { chrome.action.setBadgeText({ text }); setTimeout(() => chrome.action.setBadgeText({ text: '' }), 4000); }

chrome.runtime.onInstalled.addListener(() => chrome.contextMenus.create({ id: 'send', title: 'Download with hatak', contexts: ['link', 'video', 'audio', 'image', 'page'] }));
chrome.contextMenus.onClicked.addListener((i, tab) => {
  const src = i.srcUrl && !i.srcUrl.startsWith('blob:') ? i.srcUrl : null;
  send('/add', { url: i.linkUrl || src || i.pageUrl, referer: tab?.url }).catch(() => badge('!'));
});
// Optional: hand ordinary browser downloads to the app. Chrome keeps the download if the app can't fetch it.
chrome.downloads.onCreated.addListener(async d => {
  const { capture } = await chrome.storage.local.get('capture');
  const url = d.finalUrl || d.url;
  if (!capture || d.state !== 'in_progress' || !/^https?:/.test(url) || d.incognito) return;
  try {
    await chrome.downloads.pause(d.id);
    await send('/add', { url, referer: d.referrer || null, capture: true });
    await chrome.downloads.cancel(d.id);
    chrome.downloads.erase({ id: d.id });
  } catch { chrome.downloads.resume(d.id).catch(() => {}); }
});
chrome.runtime.onMessage.addListener((m, _s, reply) => { send(m.path, m.body).then(() => reply({ ok: true }), e => reply({ error: e.message })); return true; });
