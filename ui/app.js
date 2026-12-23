const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = id => document.getElementById(id);
let jobs = [], open = true, view = 'all', conf = null, pending = null, ticket = 0;

const size = n => {
  if (n == null) return '';
  const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0;
  while (n >= 1000 && i < 4) { n /= 1000; i++; }
  return `${i && n < 100 ? n.toFixed(1) : Math.round(n)} ${u[i]}`;
};
const time = s => s == null ? '' : s < 60 ? `${s}s left` : s < 3600 ? `${Math.ceil(s / 60)} min left` : `${Math.floor(s / 3600)} h ${Math.round(s % 3600 / 60)} min left`;
const el = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
const clock = s => s ? `${Math.floor(s / 60)}:${String(Math.round(s % 60)).padStart(2, '0')}` : '';
const dots = (...a) => a.filter(Boolean).join('  ·  ');
const names = { all: 'All downloads', active: 'In progress', hold: 'Needs OK', done: 'Finished', video: 'Video and audio', file: 'Files' };
const tests = { all: () => true, active: j => !['done', 'hold'].includes(j.status), hold: j => j.status === 'hold', done: j => j.status === 'done', video: j => j.kind === 'video', file: j => j.kind === 'file' };
const blanks = {
  all: ['Nothing here yet', 'Paste a link above. hatak works out whether it is a video, a playlist or a file.'],
  active: ['Nothing in progress', 'New downloads show up here while they run.'],
  hold: ['Nothing to confirm', 'Videos without an open licence wait here until you say you may save them.'],
  done: ['No finished downloads', 'Files stay on your Mac even if you clear them from this list.'],
  video: ['No videos yet', 'Paste the address of a page that has a video on it.'],
  file: ['No files yet', 'Paste a direct link to a file, or send one from Chrome.'],
};

function info(j) {
  const got = j.total ? `${size(j.done)} of ${size(j.total)}` : j.done ? size(j.done) : '';
  const parts = {
    queued: [j.note || (open || j.now ? 'Waiting' : 'Waiting for the scheduled hours'), got],
    hold: [j.note],
    running: [j.note, got, j.speed > 1 ? `${size(j.speed)}/s` : '', time(j.eta), licence(j)],
    paused: ['Paused', got, j.note],
    done: [size(j.total), licence(j), j.note],
    error: [j.note || 'Something went wrong'],
  }[j.status];
  return dots(...parts);
}

const licence = j => j.rights?.kind === 'open' ? 'Open licence' : '';

const rows = new Map();
function row(j) {
  let r = rows.get(j.id);
  if (!r) {
    const li = el('li');
    r = { li, name: el('div', 'name'), info: el('div', 'info'), acts: el('div', 'acts'), bar: el('div', 'bar'), status: '' };
    li.append(r.name, r.acts, r.info, r.bar);
    rows.set(j.id, r);
  }
  if (r.name.textContent !== j.title) { r.name.textContent = j.title; r.name.title = j.url; }
  const t = info(j); if (r.info.textContent !== t) r.info.textContent = t;
  r.info.classList.toggle('bad', j.status === 'error');
  const early = j.status === 'queued' && (j.next_try || !open && !j.now);
  const state = [j.status, early, j.locked].join();
  if (r.status !== state) {
    r.status = state; r.li.className = j.status;
    const b = (label, fn, cls = '') => { const x = el('button', cls, label); x.setAttribute('aria-label', `${label}: ${j.title}`); x.onclick = () => fn().then(refresh, say); return x; };
    const act = what => () => invoke('act', { id: j.id, what });
    const show = open => () => invoke('show', { id: j.id, open });
    const list = j.status === 'done' ? [b('Open', show(true)), b('Show in Finder', show(false))]
      : j.status === 'hold' ? [b('Confirm rights', async () => confirmRights(j))]
      : j.locked ? [b('Enter password', async () => askPassword(j))]
      : early ? [b('Start now', act('now')), b('Pause', act('pause'))]
      : j.status === 'running' || j.status === 'queued' ? [b('Pause', act('pause'))]
      : [b(j.status === 'error' ? 'Try again' : 'Resume', act('resume'))];
    r.acts.replaceChildren(...list, b(j.status === 'done' ? 'Clear' : 'Remove', act('remove'), 'plain'));
  }
  r.bar.hidden = ['done', 'hold'].includes(j.status) || j.status !== 'running' && !j.done;
  if (!r.bar.hidden) paint(r.bar, j);
  return r.li;
}
function paint(bar, j) {
  const wait = j.status === 'running' && !j.total;
  bar.classList.toggle('wait', wait);
  const pieces = wait ? [[0, .22]] : !j.total ? [] : j.segs.length ? j.segs.map(s => [s.start / j.total, s.done / j.total]) : [[0, Math.min(1, j.done / j.total)]];
  const marks = !wait && j.total ? j.segs.filter(s => s.start) : [];
  while (bar.children.length > pieces.length + marks.length) bar.lastChild.remove();
  const at = (i, tag) => { let c = bar.children[i]; if (!c || c.localName !== tag) { const n = el(tag); c ? c.replaceWith(n) : bar.append(n); c = n; } return c; };
  pieces.forEach(([l, w], i) => { const c = at(i, 'i'); c.style.left = l * 100 + '%'; c.style.width = w * 100 + '%'; });
  marks.forEach((s, i) => { at(pieces.length + i, 'b').style.left = s.start / j.total * 100 + '%'; });
}

function draw() {
  $('viewTitle').textContent = names[view];
  const show = jobs.filter(tests[view]).reverse();
  for (const id of rows.keys()) if (!jobs.some(j => j.id === id)) rows.delete(id);
  const want = show.map(row), list = $('list');
  if (want.length !== list.children.length || want.some((w, i) => w !== list.children[i])) list.replaceChildren(...want);
  list.hidden = !show.length; $('empty').hidden = !!show.length;
  if (!show.length) { $('empty').children[0].textContent = blanks[view][0]; $('empty').children[1].textContent = blanks[view][1]; }
  document.querySelectorAll('nav [data-view]').forEach(b => {
    b.children[0].textContent = jobs.filter(tests[b.dataset.view]).length || '';
    b.dataset.view === view ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current');
  });
  const run = jobs.filter(j => j.status === 'running');
  const sum = run.reduce((a, j) => a + j.speed, 0);
  if (!said) $('total').textContent = run.length ? `${run.length} downloading at ${size(sum)}/s` : 'Idle';
  $('pauseAll').disabled = !jobs.some(j => j.status === 'running' || j.status === 'queued');
  $('resumeAll').disabled = !jobs.some(j => j.status === 'paused' || j.status === 'error');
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
$('passNo').onclick = () => $('passBox').close();
$('own').onchange = () => { $('addGo').disabled = pending.needs && !$('own').checked; };

const pick = async from => (await invoke('plugin:dialog|open', { options: { directory: true, defaultPath: from } })) || from;

$('quick').onsubmit = e => { e.preventDefault(); begin($('link').value); };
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
$('many').onclick = () => { options($('manyQ')); $('manyOwn').checked = false; tally(); $('manyBox').showModal(); $('links').focus(); };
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
$('pauseAll').onclick = async () => { for (const j of jobs) if (j.status === 'running' || j.status === 'queued') await invoke('act', { id: j.id, what: 'pause' }); refresh(); };
$('resumeAll').onclick = async () => { for (const j of jobs) if (j.status === 'paused' || j.status === 'error') await invoke('act', { id: j.id, what: 'resume' }); refresh(); };
document.querySelectorAll('nav [data-view]').forEach(b => b.onclick = () => { view = b.dataset.view; draw(); });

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
  $('token').textContent = conf.token; $('setError').textContent = ''; $('copy').textContent = 'Copy'; $('setBox').showModal(); version();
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

(async () => {
  conf = await invoke('settings'); limit();
  await listen('link', e => { document.querySelectorAll('dialog[open]').forEach(d => d.close()); begin(e.payload.url, e.payload.referer); });
  await refresh(); setInterval(refresh, 500); $('link').focus();
})();
