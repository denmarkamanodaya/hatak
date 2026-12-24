// The download table: rows, sorting, search, selection, keyboard and the right-click menu.
let view = 'all', sort = { key: 'added', dir: -1 }, picked = new Set(), anchor = null, lead = null;

const views = {
  all: () => true,
  active: j => !['done', 'hold'].includes(j.status),
  hold: j => j.status === 'hold',
  done: j => j.status === 'done',
};
// The rest of the lists are categories, which the app works out for each download.
const inView = (j, v) => views[v] ? views[v](j) : j.category === v;
const blanks = {
  all: ['Nothing here yet', 'Add a link. hatak works out whether it is a video, a playlist or a file.'],
  active: ['Nothing in progress', 'New downloads show up here while they run.'],
  hold: ['Nothing to confirm', 'Videos without an open licence wait here until you say you may save them.'],
  done: ['No finished downloads', 'Files stay on your Mac even if you clear them from this list.'],
};

const order = ['running', 'queued', 'paused', 'hold', 'error', 'done'];
const columns = [
  { key: 'name', label: 'Name', value: j => j.title },
  { key: 'size', label: 'Size', value: j => j.total ?? (j.done || null) },
  { key: 'status', label: 'Status', value: j => order.indexOf(j.status) },
  { key: 'left', label: 'Time left', value: j => j.status === 'running' ? j.eta : null },
  { key: 'speed', label: 'Speed', value: j => j.status === 'running' ? j.speed : null },
  { key: 'added', label: 'Added', value: j => j.created },
];
const byName = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
function compare(a, b) {
  const get = columns.find(c => c.key === sort.key).value, x = get(a), y = get(b);
  if (x == null || y == null) { if (x != y) return x == null ? 1 : -1; } // blanks stay last either way
  else { const d = typeof x === 'string' ? byName.compare(x, y) : x - y; if (d) return d * sort.dir; }
  return b.id - a.id;
}

const today = () => new Date().setHours(0, 0, 0, 0);
function added(seconds) {
  const d = new Date(seconds * 1000), days = Math.round((today() - new Date(d).setHours(0, 0, 0, 0)) / 864e5);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return d.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: d.getFullYear() === new Date().getFullYear() ? undefined : '2-digit' });
}
function statusText(j) {
  switch (j.status) {
    case 'done': return 'Finished';
    case 'hold': return 'Needs OK';
    case 'paused': return 'Paused';
    case 'error': return j.note || 'Something went wrong';
    case 'queued': return j.note || (open || j.now ? 'Waiting' : 'Waiting for the scheduled hours');
    default: return j.note && j.speed <= 1 ? j.note : j.total ? `${Math.min(100, Math.floor(j.done / j.total * 100))}%` : 'Downloading';
  }
}
const hasBar = j => j.status === 'running' || !!j.done && !!j.total && ['paused', 'queued'].includes(j.status);

const icon = name => {
  const ns = 'http://www.w3.org/2000/svg', s = document.createElementNS(ns, 'svg'), u = document.createElementNS(ns, 'use');
  u.setAttribute('href', `#i-${name}`); s.setAttribute('aria-hidden', 'true'); s.append(u); return s;
};
const put = (node, text) => { if (node.textContent !== text) node.textContent = text; };
const set = (node, key, value) => { if (node.getAttribute(key) !== value) node.setAttribute(key, value); };

// Rows are kept between refreshes, so scrolling and clicking aren't disturbed.
const rows = new Map();
function row(j) {
  let r = rows.get(j.id);
  if (!r) {
    const cell = cls => { const c = el('td', cls); c.setAttribute('role', 'gridcell'); return c; };
    const tr = el('tr'), name = el('div', 'name'), state = el('div', 'state');
    r = { tr, title: el('span'), icon: icon(j.category), bar: el('div', 'bar'), state: el('span'),
      size: cell('num'), left: cell('num'), speed: cell('num x-speed'), added: cell('num x-added') };
    const first = cell(), third = cell();
    name.append(r.icon, r.title); first.append(name);
    state.append(r.bar, r.state); third.append(state);
    tr.append(first, r.size, third, r.left, r.speed, r.added);
    tr.dataset.id = j.id; tr.id = `row${j.id}`; tr.setAttribute('role', 'row');
    rows.set(j.id, r);
  }
  const live = j.status === 'running';
  put(r.title, j.title); set(r.title, 'title', j.title);
  set(r.icon.firstChild, 'href', `#i-${j.category}`);
  put(r.size, size(j.total ?? (j.done || null)));
  put(r.state, statusText(j)); set(r.state, 'title', info(j));
  put(r.left, live ? time(j.eta) : ''); put(r.speed, live && j.speed > 1 ? `${size(j.speed)}/s` : ''); put(r.added, added(j.created));
  r.bar.hidden = !hasBar(j) || live && statusText(j) === j.note; // a note needs the whole column
  if (!r.bar.hidden) paint(r.bar, j);
  if (r.tr.className !== j.status) r.tr.className = j.status;
  set(r.tr, 'aria-selected', String(picked.has(j.id)));
  return r.tr;
}

let shown = [];
function drawTable() {
  for (const id of rows.keys()) if (!jobs.some(j => j.id === id)) rows.delete(id);
  const find = $('search').value.trim().toLowerCase();
  const list = jobs.filter(j => inView(j, view) && (!find || `${j.title} ${j.url}`.toLowerCase().includes(find))).sort(compare);
  shown = list.map(j => j.id);
  // Only rows you can see stay selected, so Remove never touches a hidden one.
  picked = new Set(shown.filter(id => picked.has(id)));
  if (!shown.includes(lead)) lead = null;
  if (!shown.includes(anchor)) anchor = lead;
  const want = list.map(row), body = $('list');
  if (want.length !== body.children.length || want.some((w, i) => w !== body.children[i])) body.replaceChildren(...want);
  lead == null ? $('scroll').removeAttribute('aria-activedescendant') : set($('scroll'), 'aria-activedescendant', `row${lead}`);

  $('scroll').hidden = !list.length; $('empty').hidden = !!list.length;
  if (!list.length) {
    const [title, text] = find ? ['No matches', `Nothing in this list matches “${$('search').value.trim()}”.`] : blanks[view] || [`Nothing in ${view}`, 'Downloads of this type show up here.'];
    put($('empty').querySelector('h2'), title); put($('empty').querySelector('p'), text);
    $('emptyAdd').hidden = !!find || view !== 'all';
  }
  document.querySelectorAll('nav [data-view]').forEach(b => {
    put(b.querySelector('span'), String(jobs.filter(j => inView(j, b.dataset.view)).length || ''));
    b.dataset.view === view ? b.setAttribute('aria-current', 'page') : b.removeAttribute('aria-current');
  });
  $('tPause').disabled = !chosen().some(canPause);
  $('tResume').disabled = !chosen().some(canResume);
  $('tRemove').disabled = !picked.size;
}

const chosen = () => jobs.filter(j => picked.has(j.id));
const canPause = j => j.status === 'running' || j.status === 'queued';
const canResume = j => j.status === 'paused' || j.status === 'error';
const each = async (list, what) => { try { for (const j of list) await invoke('act', { id: j.id, what }); } catch (e) { say(e); } refresh(); };
function resume() {
  const list = chosen().filter(canResume);
  if (list.length === 1 && list[0].locked) askPassword(list[0]); else each(list, 'resume');
}
const pause = () => each(chosen().filter(canPause), 'pause');
function remove() {
  const list = chosen();
  if (!list.length) return;
  if (list.every(j => j.status === 'done')) return each(list, 'remove');
  $('removeTitle').textContent = list.length === 1 ? `Remove ${list[0].title}?` : `Remove ${list.length} downloads?`;
  $('removeGo').onclick = () => { each(list, 'remove'); };
  $('removeBox').showModal(); $('removeGo').focus();
}
$('tResume').onclick = resume; $('tPause').onclick = pause; $('tRemove').onclick = remove;

// Column headings
$('heads').append(...columns.map(c => {
  const th = el('th', `c-${c.key}`), b = el('button', '', c.label);
  th.setAttribute('role', 'columnheader'); th.append(b);
  b.onclick = () => { sort = { key: c.key, dir: sort.key === c.key ? -sort.dir : c.key === 'added' ? -1 : 1 }; heads(); draw(); };
  return th;
}));
const heads = () => columns.forEach((c, i) => {
  const th = $('heads').children[i];
  c.key === sort.key ? th.setAttribute('aria-sort', sort.dir > 0 ? 'ascending' : 'descending') : th.removeAttribute('aria-sort');
});
heads();

document.querySelectorAll('nav [data-view]').forEach(b => b.onclick = () => { view = b.dataset.view; picked.clear(); $('scroll').scrollTop = 0; draw(); });
$('search').oninput = draw;
$('search').onkeydown = e => { if (e.key === 'Escape') { $('search').value = ''; draw(); $('scroll').focus(); } };

// Selection
function select(id, { add = false, range = false } = {}) {
  if (range && anchor != null) {
    const [a, b] = [shown.indexOf(anchor), shown.indexOf(id)].sort((x, y) => x - y);
    picked = new Set(shown.slice(a, b + 1));
  } else {
    if (!add) picked = new Set([id]); else if (!picked.delete(id)) picked.add(id);
    anchor = id;
  }
  lead = id; draw();
}
const rowId = e => { const r = e.target.closest('tbody tr'); return r ? Number(r.dataset.id) : null; };
const job = id => jobs.find(j => j.id === id);
function openRow(id) { const j = job(id); if (!j) return; j.status === 'done' ? actions(j)[0][1]() : showDetail(id); }
$('scroll').onclick = e => {
  if (e.target.closest('thead')) return;
  const id = rowId(e);
  if (id != null) select(id, { add: e.metaKey, range: e.shiftKey }); else { picked.clear(); draw(); }
};
$('scroll').ondblclick = e => { const id = rowId(e); if (id != null) openRow(id); };
$('scroll').onkeydown = e => {
  if (e.target !== $('scroll')) return;
  const at = shown.indexOf(lead), last = shown.length - 1;
  const to = { ArrowDown: Math.min(last, at + 1), ArrowUp: at < 0 ? last : Math.max(0, at - 1), Home: 0, End: last }[e.key];
  if (to != null && last >= 0) { select(shown[to], { range: e.shiftKey }); rows.get(shown[to]).tr.scrollIntoView({ block: 'nearest' }); }
  else if (e.key === 'a' && e.metaKey) { picked = new Set(shown); draw(); }
  else if (e.key === ' ') { chosen().some(canPause) ? pause() : resume(); }
  else if (e.key === 'Enter') { if (lead != null) openRow(lead); }
  else if (e.key === 'Backspace' || e.key === 'Delete') remove();
  else return;
  e.preventDefault();
};

// Right-click menu
function copyText(text) {
  const t = el('textarea', '', text); document.body.append(t); t.select();
  const ok = document.execCommand('copy'); t.remove(); $('scroll').focus();
  say(ok ? 'Link copied' : 'The link could not be copied');
}
function openMenu(x, y) {
  const list = chosen(), one = list.length === 1 ? list[0] : null, groups = [];
  if (one) groups.push(actions(one), [['Details', () => showDetail(one.id)], ['Copy link', () => copyText(one.url)]]);
  else if (list.length) groups.push([list.some(canPause) && ['Pause', pause], list.some(canResume) && ['Resume', resume]]);
  if (list.length) groups.push([[list.every(j => j.status === 'done') ? 'Clear from list' : 'Remove', remove]]);
  groups.push([jobs.some(canPause) && ['Pause all', pauseAll], jobs.some(canResume) && ['Resume all', resumeAll]]);
  const parts = groups.map(g => g.filter(Boolean)).filter(g => g.length).map(g => g.map(([label, fn]) => {
    const b = el('button', '', label); b.setAttribute('role', 'menuitem'); b.onclick = () => { closeMenu(); fn(); }; return b;
  }));
  if (!parts.length) return;
  const menu = $('menu');
  menu.replaceChildren(...parts.flatMap((g, i) => i ? [el('hr'), ...g] : g));
  menu.hidden = false;
  menu.style.left = `${Math.max(4, Math.min(x, innerWidth - menu.offsetWidth - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(y, innerHeight - menu.offsetHeight - 4))}px`;
  menu.querySelector('button').focus();
}
function closeMenu() { if (!$('menu').hidden) { $('menu').hidden = true; $('scroll').focus(); } }
document.addEventListener('contextmenu', e => {
  if (e.target.closest('input, textarea, code')) return;
  e.preventDefault(); closeMenu();
  if (!e.target.closest('#scroll, #empty')) return;
  const id = rowId(e);
  if (id == null) { picked.clear(); draw(); } else if (!picked.has(id)) select(id);
  openMenu(e.clientX, e.clientY);
});
document.addEventListener('mousedown', e => { if (!e.target.closest('#menu')) closeMenu(); });
addEventListener('blur', closeMenu); addEventListener('resize', closeMenu);
$('menu').onkeydown = e => {
  const all = [...$('menu').querySelectorAll('button')], at = all.indexOf(document.activeElement);
  if (e.key === 'ArrowDown') all[(at + 1) % all.length].focus();
  else if (e.key === 'ArrowUp') all[(at - 1 + all.length) % all.length].focus();
  else if (e.key === 'Escape' || e.key === 'Tab') closeMenu();
  else return;
  e.preventDefault();
};
