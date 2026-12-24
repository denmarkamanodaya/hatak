// The details box for one download. It follows the download while it is open.
let watched = null, seen = new Map();

function showDetail(id) {
  watched = id; seen = new Map();
  drawDetail();
  if (!$('detail').open) $('detail').showModal();
}
$('detail').onclose = () => { watched = null; $('scroll').focus(); };

/// A part counts as downloading if it grew in the last two seconds.
function partState(j, s) {
  if (s.done >= s.end - s.start) return 'Finished';
  if (j.status !== 'running') return 'Stopped';
  const now = Date.now(), last = seen.get(s.start);
  if (!last || last.done !== s.done) { seen.set(s.start, { done: s.done, at: last ? now : 0 }); return last ? 'Downloading' : 'Waiting'; }
  return now - last.at < 2000 ? 'Downloading' : 'Waiting';
}

function drawDetail() {
  if (watched == null) return;
  const j = job(watched);
  if (!j) return $('detail').close();
  put($('dTitle'), j.title);
  if ($('detail').className !== j.status) $('detail').className = j.status;
  const live = j.status === 'running', got = j.done && j.status !== 'done';
  const facts = [
    ['Status', live && !j.note ? 'Downloading' : statusText(j)],
    ['Note', j.note !== statusText(j) && j.note],
    [got ? 'Downloaded' : 'Size', got ? j.total ? `${size(j.done)} of ${size(j.total)}` : size(j.done) : size(j.total)],
    ['Speed', live && j.speed > 1 && `${size(j.speed)}/s`],
    ['Time left', live && time(j.eta)],
    ['Licence', j.rights && (j.rights.kind === 'open' ? j.rights.licence : 'You confirmed your rights')],
    [j.path ? 'Saved in' : 'Save in', j.path ? j.path.slice(0, j.path.lastIndexOf('/')) : j.dir],
    ['Link', j.url],
  ].filter(f => f[1]);
  const box = $('dFacts');
  if (facts.length * 2 !== box.children.length) box.replaceChildren(...facts.flatMap(() => [el('dt'), el('dd')]));
  facts.forEach(([k, v], i) => { put(box.children[i * 2], k); put(box.children[i * 2 + 1], v); set(box.children[i * 2 + 1], 'title', v); });

  const parts = j.status === 'done' ? [] : [...j.segs].sort((a, b) => a.start - b.start);
  $('dBar').hidden = !hasBar(j);
  if (!$('dBar').hidden) paint($('dBar'), j, parts);
  $('dParts').hidden = parts.length < 2;
  const body = $('dParts').querySelector('tbody');
  while (body.children.length > parts.length) body.lastChild.remove();
  while (body.children.length < parts.length) { const tr = el('tr'); tr.append(el('td'), el('td', 'num'), el('td', 'num'), el('td', 'num')); body.append(tr); }
  parts.forEach((s, i) => [String(i + 1), size(s.done), size(s.end - s.start), partState(j, s)].forEach((t, k) => put(body.children[i].children[k], t)));

  const [label, run] = actions(j)[0];
  put($('dAct'), label); $('dAct').onclick = run;
}
