const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = id => document.getElementById(id);
let jobs = [], open = true, conf = null, pending = null, ticket = 0;

const size = n => {
  if (n == null) return '';
  const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0;
  while (n >= 1000 && i < 4) { n /= 1000; i++; }
  return `${i && n < 100 ? n.toFixed(1) : Math.round(n)} ${u[i]}`;
};
const time = s => s == null ? '' : s < 60 ? `${s}s` : s < 3600 ? `${Math.ceil(s / 60)} min` : `${Math.floor(s / 3600)} h ${Math.round(s % 3600 / 60)} min`;
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
const clock = s => s ? `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}` : '';
const dots = (...a) => a.filter(Boolean).join('  ·  ');
function info(j) {
  const got = j.total ? `${size(j.done)} of ${size(j.total)}` : j.done ? size(j.done) : '';
  const parts = {
    queued: [j.note || (open || j.now ? 'Waiting' : 'Waiting for the scheduled hours'), got],
    hold: [j.note],
    running: [j.note, got, j.speed > 1 ? `${size(j.speed)}/s` : '', j.eta != null && `${time(j.eta)} left`, licence(j)],
    paused: ['Paused', got, j.note],
    done: [size(j.total), licence(j), j.note],
    error: [j.note || 'Something went wrong'],
  }[j.status];
  return dots(...parts);
}

const licence = j => j.rights?.kind === 'open' ? 'Open licence' : '';

const act = (id, what) => invoke('act', { id, what }).then(refresh, say);
/// What can be done with a download, most useful first. The menu and the details box both use this list.
function actions(j) {
  const go = what => () => act(j.id, what);
  const show = open => () => invoke('show', { id: j.id, open }).catch(say);
  if (j.status === 'done') return [['Open', show(true)], ['Show in Finder', show(false)]];
  if (j.status === 'hold') return [['Confirm rights', () => confirmRights(j)]];
  if (j.locked) return [['Enter password', () => askPassword(j)]];
  if (j.status === 'queued' && (j.next_try || !open && !j.now)) return [['Start now', go('now')], ['Pause', go('pause')]];
  if (j.status === 'running' || j.status === 'queued') return [['Pause', go('pause')]];
  return [[j.status === 'error' ? 'Try again' : 'Resume', go('resume')]];
}
// Draws a progress bar. `segs` are the parts of a split file; leave them out for one plain bar.
function paint(bar, j, segs = []) {
  const wait = j.status === 'running' && !j.total;
  bar.classList.toggle('wait', wait);
  const pieces = wait ? [[0, .22]] : !j.total ? [] : segs.length ? segs.map(s => [s.start / j.total, s.done / j.total]) : [[0, Math.min(1, j.done / j.total)]];
  const marks = !wait && j.total ? segs.filter(s => s.start) : [];
  while (bar.children.length > pieces.length + marks.length) bar.lastChild.remove();
  const at = (i, tag) => { let c = bar.children[i]; if (!c || c.localName !== tag) { const n = el(tag); c ? c.replaceWith(n) : bar.append(n); c = n; } return c; };
  pieces.forEach(([l, w], i) => { const c = at(i, 'i'); c.style.left = l * 100 + '%'; c.style.width = w * 100 + '%'; });
  marks.forEach((s, i) => { at(pieces.length + i, 'b').style.left = s.start / j.total * 100 + '%'; });
}

function draw() {
  drawTable(); drawDetail();
  const run = jobs.filter(j => j.status === 'running');
  const sum = run.reduce((a, j) => a + j.speed, 0);
  if (!said) $('total').textContent = run.length ? `${run.length} downloading at ${size(sum)}/s` : 'Idle';
}
let said = 0;
function say(m) { $('total').textContent = String(m); clearTimeout(said); said = setTimeout(() => { said = 0; draw(); }, 5000); }
async function refresh() { try { ({ jobs, open } = await invoke('snapshot')); draw(); } catch (e) { say(e); } }

function options(sel, heights) {
  const o = [['best', 'Best available']];
  (heights || [2160, 1080, 720, 480]).forEach(h => o.push([String(h), `${h}p${h === 2160 ? ' (4K)' : ''}`]));
  if (heights && !heights.length) o.length = 1;
  o.push(['mp3', 'Audio only, MP3'], ['m4a', 'Audio only, M4A']);
  sel.replaceChildren(...o.map(([v, t]) => new Option(t, v)));
}
async function begin(url, referer) {
  url = url.trim(); if (!url) return;
  const mine = ++ticket;
  pending = { url, referer, dir: null };
  $('addTitle').textContent = 'Checking the link';
  $('addMeta').textContent = url.length > 90 ? url.slice(0, 90) + '…' : url;
  $('addError').textContent = ''; $('addFields').hidden = true; $('addGo').disabled = true; $('sha').value = ''; $('subs').checked = false; $('own').checked = false; $('pass').value = '';
  if (!$('addBox').open) $('addBox').showModal();
  try {
    const r = await invoke('inspect', { url });
    if (mine !== ticket || !$('addBox').open) return;
    if (r.kind === 'playlist') { $('addBox').close(); return choose(r.playlist, referer); }
    const isVideo = pending.isVideo = r.kind === 'video';
    const needs = pending.needs = isVideo && !r.open;
    if (isVideo) {
      const v = r.video;
      $('addTitle').textContent = pending.title = v.title;
      $('addMeta').textContent = dots(v.site === 'Generic' ? '' : v.site, clock(v.seconds), r.open);
      options($('quality'), v.has_video ? v.heights : []);
    } else {
      $('addTitle').textContent = pending.title = r.name;
      $('addMeta').textContent = dots(size(r.size), r.resumable ? 'Can be paused and resumed' : 'This site doesn’t support resume', r.plain && 'FTP isn’t encrypted, so others on the network can read it');
    }
    $('qRow').hidden = !isVideo; $('subRow').hidden = !isVideo || !r.video.subs; $('shaRow').hidden = isVideo;
    $('passRow').hidden = !r.locked; $('rights').hidden = !needs;
    $('addDir').textContent = conf.dir; $('addFields').hidden = false; $('addGo').disabled = needs;
    (needs ? $('own') : r.locked ? $('pass') : $('addGo')).focus();
  } catch (e) {
    if (mine !== ticket) return;
    $('addTitle').textContent = 'Can’t download this link'; $('addMeta').textContent = ''; $('addError').textContent = String(e);
  }
}
// A page with several videos: tick the ones to add.
let found = [];
function choose(p, referer) {
  found = p.items.map(i => ({ ...i, referer, on: true }));
  $('listTitle').textContent = p.title; $('listOwn').checked = false; $('listError').textContent = '';
  options($('listQ'));
  $('items').replaceChildren(...found.map(i => {
    const li = el('li'), label = el('label'), box = el('input'); box.type = 'checkbox'; box.checked = true;
    box.onchange = () => { i.on = box.checked; count(); };
    label.append(box, el('span', 'path', i.title), el('span', 'quiet', clock(i.seconds))); li.append(label); return li;
  }));
  const count = () => {
    const n = found.filter(i => i.on).length;
    $('listMeta').textContent = dots('Playlist', p.more ? `First ${found.length} videos` : `${found.length} videos`, `${n} selected`);
    $('listGo').textContent = `Add ${n} ${n === 1 ? 'video' : 'videos'}`; $('listGo').disabled = !n;
    $('listAll').textContent = n === found.length ? 'Select none' : 'Select all';
  };
  $('listAll').onclick = () => {
    const on = !found.every(i => i.on);
    found.forEach(i => i.on = on); $('items').querySelectorAll('input').forEach(b => b.checked = on); count();
  };
  count(); $('listBox').showModal();
}
$('listGo').onclick = async e => {
  e.preventDefault();
  try {
    await invoke('add_all', { jobs: found.filter(i => i.on).map(i => ({ url: i.url, title: i.title, referer: i.referer || null, kind: 'video', quality: $('listQ').value, own: $('listOwn').checked })) });
    $('listBox').close(); $('link').value = ''; refresh();
  } catch (x) { $('listError').textContent = String(x); }
};

function confirmRights(j) {
  $('okTitle').textContent = j.title;
  $('okGo').onclick = () => { invoke('act', { id: j.id, what: 'confirm' }).then(refresh, say); };
  $('okBox').showModal();
}
function askPassword(j) {
  $('passFor').textContent = new URL(j.url).host; $('passAgain').value = '';
  $('passGo').onclick = () => { invoke('unlock', { id: j.id, password: $('passAgain').value }).then(refresh, say); $('passAgain').value = ''; };
  $('passBox').showModal(); $('passAgain').focus();
}
document.querySelectorAll('.cancel').forEach(b => b.onclick = () => b.closest('dialog').close());
$('own').onchange = () => { $('addGo').disabled = pending.needs && !$('own').checked; };

const pick = async from => (await invoke('plugin:dialog|open', { options: { directory: true, defaultPath: from } })) || from;

function askLink(text) {
  if (text != null) $('link').value = text;
  $('linkBox').showModal(); $('link').focus(); $('link').select();
}
$('new').onclick = $('emptyAdd').onclick = () => askLink();
$('quick').onsubmit = e => { e.preventDefault(); if (!$('link').value.trim()) return; $('linkBox').close(); begin($('link').value); };
// Paste anywhere in the window. WebKit only sends the paste when beforepaste is handled.
const typing = () => document.querySelector('dialog[open]') || document.activeElement.matches('input, textarea');
document.addEventListener('beforepaste', e => { if (!typing()) e.preventDefault(); });
document.addEventListener('paste', e => {
  if (typing()) return;
  e.preventDefault();
  const text = e.clipboardData.getData('text/plain').trim();
  if (/\s/.test(text)) askMany(text); else askLink(text);
});
$('addPick').onclick = async () => { const from = pending.dir || conf.dir, to = await pick(from); if (to !== from) pending.dir = to; $('addDir').textContent = to; };
$('addGo').onclick = async e => {
  e.preventDefault();
  try {
    let url = pending.url;
    if ($('pass').value) { const u = new URL(url); u.password = $('pass').value; url = u.href; }
    await invoke('add', { job: { url, own: !!pending.needs && $('own').checked, kind: pending.isVideo ? 'video' : 'file', title: pending.title, dir: pending.dir, referer: pending.referer || null,
      quality: pending.isVideo ? $('quality').value : 'best', subs: pending.isVideo && $('subs').checked, sha256: pending.isVideo ? null : $('sha').value } });
    $('pass').value = ''; $('addBox').close(); $('link').value = ''; refresh();
  } catch (x) { $('addError').textContent = String(x); }
};
const tally = async () => {
  $('manyError').textContent = '';
  try { const n = (await invoke('expand', { text: $('links').value })).length; $('manyCount').textContent = n ? `${n} ${n === 1 ? 'download' : 'downloads'}` : ''; }
  catch (x) { $('manyCount').textContent = ''; $('manyError').textContent = String(x); }
};
$('links').oninput = tally;
const askMany = text => { if (text != null) $('links').value = text; options($('manyQ')); $('manyOwn').checked = false; tally(); $('manyBox').showModal(); $('links').focus(); };
$('many').onclick = () => askMany();
$('manyGo').onclick = async e => {
  e.preventDefault();
  try {
    const urls = await invoke('expand', { text: $('links').value });
    const bad = await invoke('add_all', { jobs: urls.map(url => ({ url, quality: $('manyQ').value, own: $('manyOwn').checked })) });
    $('links').value = bad.join('\n'); refresh();
    if (!bad.length) return $('manyBox').close();
    await tally(); $('manyError').textContent = 'These aren’t links hatak can use, so they weren’t added.';
  } catch (x) { $('manyError').textContent = String(x); }
};
const pauseAll = async () => { for (const j of jobs) if (j.status === 'running' || j.status === 'queued') await invoke('act', { id: j.id, what: 'pause' }); refresh(); };
const resumeAll = async () => { for (const j of jobs) if (j.status === 'paused' || j.status === 'error') await invoke('act', { id: j.id, what: 'resume' }); refresh(); };

// Settings tabs
const tabs = [...$('tabs').children];
const tab = n => tabs.forEach((b, i) => { b.setAttribute('aria-selected', i === n); b.tabIndex = i === n ? 0 : -1; $(`pane${i}`).hidden = i !== n; });
tabs.forEach((b, i) => {
  b.onclick = () => tab(i);
  b.onkeydown = e => { const to = i + ({ ArrowRight: 1, ArrowLeft: -1 }[e.key] || 0); if (to !== i && tabs[to]) { tab(to); tabs[to].focus(); } };
});

let newDir;
const version = async () => { $('ver').textContent = `yt-dlp ${await invoke('tool_version')}`; };
const hhmm = m => `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
const mins = id => { const [h, m] = $(id).value.split(':').map(Number); return h * 60 + m || 0; };
const week = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
$('days').append(...week.map(d => { const b = el('button', '', d); b.type = 'button'; b.onclick = () => b.setAttribute('aria-pressed', b.getAttribute('aria-pressed') !== 'true'); return b; }));
$('openSettings').onclick = () => {
  const w = conf.schedule;
  $('sSort').checked = conf.sort; $('sOn').checked = w.on; $('sStart').value = hhmm(w.start); $('sEnd').value = hhmm(w.end);
  [...$('days').children].forEach((b, i) => b.setAttribute('aria-pressed', w.days[i]));
  newDir = conf.dir; $('setDir').textContent = newDir; $('sMax').value = conf.max_active; $('sCon').value = conf.connections; $('sLim').value = conf.limit_kb;
  $('token').textContent = conf.token; $('setError').textContent = ''; $('copy').textContent = 'Copy'; tab(0); $('setBox').showModal(); version();
};
$('setPick').onclick = async () => { newDir = await pick(newDir); $('setDir').textContent = newDir; };
$('copy').onclick = () => {
  const r = document.createRange(); r.selectNodeContents($('token')); const s = getSelection(); s.removeAllRanges(); s.addRange(r);
  $('copy').textContent = document.execCommand('copy') ? 'Copied' : 'Press Cmd+C';
};
$('upd').onclick = async () => {
  $('upd').disabled = true; $('ver').textContent = 'Updating…'; $('setError').textContent = '';
  try { $('ver').textContent = `yt-dlp ${await invoke('tool_update')}`; } catch (e) { $('setError').textContent = String(e); version(); }
  $('upd').disabled = false;
};
$('setGo').onclick = async e => {
  e.preventDefault();
  const n = id => Math.max(0, Math.floor(Number($(id).value) || 0));
  try { conf = await invoke('save_settings', { value: { dir: newDir, max_active: n('sMax'), connections: n('sCon'), limit_kb: n('sLim'), token: '', sort: $('sSort').checked,
    schedule: { on: $('sOn').checked, start: mins('sStart'), end: mins('sEnd'), days: [...$('days').children].map(b => b.getAttribute('aria-pressed') === 'true') } } }); $('setBox').close(); limit(); }
  catch (x) { $('setError').textContent = String(x); }
};
const limit = () => {
  const w = conf.schedule, picked = week.filter((_, i) => w.days[i]);
  $('limit').textContent = dots(conf.limit_kb && `Limited to ${size(conf.limit_kb * 1024)}/s`,
    w.on && (picked.length ? `Schedule ${hhmm(w.start)} to ${hhmm(w.end)}, ${picked.length === 7 ? 'every day' : picked.join(' ')}` : 'Schedule has no days, so nothing starts by itself'));
};

// The other scripts load after this one, so wait for them.
addEventListener('DOMContentLoaded', async () => {
  conf = await invoke('settings'); limit();
  await listen('link', e => { document.querySelectorAll('dialog[open]').forEach(d => d.close()); begin(e.payload.url, e.payload.referer); });
  await refresh(); setInterval(refresh, 500);
});
